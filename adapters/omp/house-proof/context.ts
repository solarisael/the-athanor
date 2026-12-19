import { readFileSync } from "node:fs";
import path from "node:path";
import { HostUnavailable, hostCommand, sendHostCommand, type HostBinding } from "./host.ts";
import { AUTOMATIC_CONTEXT_IO_TIMEOUT_MS } from "./constants.ts";
import type { ResolvedRecallMode } from "./recall-policy.ts";
import type { ExtensionContext } from "@oh-my-pi/pi-coding-agent/extensibility/extensions";

export const DEFAULT_TURN_CONTEXT_TYPE = "athanor-turn-context";

export const CONTEXT_BLOCK_TYPES = {
  "room-context": "athanor-room-context",
  "routing-mode": "athanor-routing-mode",
  "wake-context": "athanor-wake-context",
  "anamnesis-wake": "athanor-anamnesis-wake",
  "keyword-directive": "athanor-keyword-directive",
  "hallway-bell": "athanor-hallway-bell",
  "recall-context": "athanor-recall-context",
  "presence-context": "athanor-presence-context",
} as const;

export type ContextBlockKind = keyof typeof CONTEXT_BLOCK_TYPES;
export type ContextBlock = { kind: ContextBlockKind; content: string; details: Record<string, unknown> | null; timestamp: number };
export type PreparedTurn = { turnId: string; blocks: ContextBlock[] };
export type NativeLessonPlan = {
  token: string;
  requiresCredential: boolean;
  turnId: string;
  rules: Array<{ rule: Record<string, unknown>; block: boolean }>;
  warnings: string[];
};
export type SystemPromptAppendix = {
  text: string;
  hash: string;
  mode: ResolvedRecallMode;
};

export type TurnContextMessage = {
  text: string;
  hash: string;
  customType?: string;
};

export type PreparedContext = {
  turns: PreparedTurn[];
  replayed: boolean;
  nativeOwned: boolean;
  adoptionRejection?: "unpaired-surrogate" | null;
  adoption: "native" | "preserved" | "rebuilt";
  invalidationReason: string | null;
  activities: string[];
  warnings: string[];
  // Omitted when the planned mode holds; an empty replacement retires every lesson.
  lessonRules?: NativeLessonPlan["rules"];
  coverage?: Record<string, Record<string, unknown>>;
  presenceSettlement?: { contractId: string; directiveIds: string[]; nonemptyGuardId: string | null } | null;
  presenceSettledContractId?: string | null;
  system_prompt_appendix?: SystemPromptAppendix | null;
  turn_message?: TurnContextMessage | null;
};
export type ContextPrepareRequest = {
  turnId: string;
  prompt: string;
  nativeUser: boolean;
  visibleTurnIds: string[];
  history: Array<{ kind: "user" | "assistant" | "generated"; text: string; turnId: string | null }>;
  existingBlockKinds: ContextBlockKind[];
  contextCharacters: number;
  contextWindowTokens?: number;
  compactionThresholdTokens?: number;
  userTurnOrdinal: number;
  freshConversation: boolean;
  activeProject: string | null;
  toolEvidenceRevision: number;
  toolEvidenceEpoch: string;
  previousRequest?: { traceId: string; spanId: string; providerRequestId: string | null } | null;
  capabilities: { automaticRecall: boolean; topLevel: boolean };
  planToken: string;
  credential?: string;
  legacyMemo: { version: number; turns: PreparedTurn[] } | null;
  recallTelemetryOverride?: string;
  legacyRejection?: "unpaired-surrogate" | null;
  priorPresence: { frameId: string; frameRendered: string } | null;
  deliverTurnMessage?: boolean;
};


type ThresholdFailure = "missing" | "threw";
const warnedThresholdFailures = new Set<ThresholdFailure>();

function warnThresholdFailureOnce(failure: ThresholdFailure, detail: string): void {
  if (warnedThresholdFailures.has(failure)) return;

  warnedThresholdFailures.add(failure);
  console.warn(`[athanor] ${detail}; compaction threshold omitted`);
}

/**
 * Where OMP fires auto-compaction on the active model, in OMP's own words.
 * Undefined when OMP reports no threshold: compaction is off or the window is
 * unknown. That is a state and warns nothing. Undefined also when OMP has no
 * getContextBreakdown or the call throws: each failure warns once per process.
 * Neither costs the turn its context.
 */
export async function ompCompactionThreshold(
  ctx: Partial<Pick<ExtensionContext, "getContextBreakdown">>,
): Promise<number | undefined> {
  if (typeof ctx.getContextBreakdown !== "function") {
    warnThresholdFailureOnce("missing", "OMP exposes no getContextBreakdown");
    return undefined;
  }

  let threshold: number | undefined;
  try {
    threshold = (await ctx.getContextBreakdown())?.thresholdTokens;
  } catch (error) {
    warnThresholdFailureOnce("threw", `getContextBreakdown threw: ${error instanceof Error ? error.message : String(error)}`);
    return undefined;
  }

  return typeof threshold === "number" && Number.isFinite(threshold) && threshold > 0 ? threshold : undefined;
}

/** The active model's context window, and OMP's compaction point on it when OMP gave one. */
export function modelContextWindow(
  model: { contextWindow?: unknown } | undefined,
  compactionThresholdTokens: number | undefined,
): Pick<ContextPrepareRequest, "contextWindowTokens" | "compactionThresholdTokens"> {
  const window = Number(model?.contextWindow);

  if (!Number.isFinite(window) || window < 1) return {};

  const contextWindowTokens = Math.round(window);

  if (compactionThresholdTokens === undefined) return { contextWindowTokens };
  return { contextWindowTokens, compactionThresholdTokens };
}

export function contextBlockKind(customType: unknown): ContextBlockKind | undefined {
  return (Object.keys(CONTEXT_BLOCK_TYPES) as ContextBlockKind[]).find((kind) => CONTEXT_BLOCK_TYPES[kind] === customType);
}

function hasUnpairedUnicode(value: unknown): boolean {
  if (typeof value === "string") {
    return Array.from(value).some((character) => {
      const code = character.charCodeAt(0);
      return character.length === 1 && code >= 0xd800 && code <= 0xdfff;
    });
  }
  if (value && typeof value === "object") {
    return Object.entries(value).some(([key, child]) => hasUnpairedUnicode(key) || hasUnpairedUnicode(child));
  }
  return false;
}

type LegacyContextProposal =
  | { status: "absent" }
  | { status: "ready"; memo: { version: number; turns: PreparedTurn[] } }
  | { status: "rejected"; reason: "unpaired-surrogate" };

export function readLegacyContextProposal(roomDir: string, sessionKey: string, visibleTurns: Set<string>): LegacyContextProposal {
  const file = path.join(roomDir, ".omp", "runtime", "turn-additions", `${Bun.hash(sessionKey).toString(36)}.json`);
  let value: any;
  try {
    value = JSON.parse(readFileSync(file, "utf8"));
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return { status: "absent" };
    throw error;
  }
  if (value?.version !== 1 || !value.turns || typeof value.turns !== "object" || Array.isArray(value.turns)) {
    throw new HostUnavailable("Unsupported legacy context memo");
  }
  const turns: PreparedTurn[] = [];
  for (const [turnId, additions] of Object.entries(value.turns)) {
    if (!visibleTurns.has(turnId)) continue;
    if (!Array.isArray(additions)) throw new HostUnavailable("Invalid legacy context turn");
    if (hasUnpairedUnicode(turnId) || hasUnpairedUnicode(additions)) {
      return { status: "rejected", reason: "unpaired-surrogate" };
    }
    const blocks = additions.map((addition): ContextBlock => {
      const customType = String(addition?.customType ?? "").replace(/^solarisael-/, "athanor-");
      const kind = contextBlockKind(customType);
      if (!kind || typeof addition.content !== "string" || !Number.isFinite(addition.timestamp)) {
        throw new HostUnavailable("Invalid legacy context block");
      }
      return { kind, content: addition.content, details: addition.details ?? null, timestamp: addition.timestamp };
    });
    turns.push({ turnId, blocks });
  }
  // The legacy file remains provenance. Only the Host writes prepared turns.
  return { status: "ready", memo: { version: 1, turns } };
}

export async function planContextLessons(binding: HostBinding, request: {
  turnId: string; activeProject: string | null; managerAvailable: boolean; deadline: number;
  nativeUser: boolean; capabilities: ContextPrepareRequest["capabilities"];
}, signal?: AbortSignal): Promise<NativeLessonPlan> {
  const response = await sendHostCommand(
    hostCommand(binding, "athanor.context.lesson_plan", "context", { context_prepare: request }),
    new Set(["athanor.context.lesson_planned"]), signal, AUTOMATIC_CONTEXT_IO_TIMEOUT_MS,
  );
  const result = response.result as NativeLessonPlan;
  if (!result || typeof result.token !== "string" || typeof result.requiresCredential !== "boolean" || !Array.isArray(result.rules)) {
    throw new HostUnavailable("Native lesson plan omitted its token or rules");
  }
  return result;
}

export async function prepareContext(binding: HostBinding, request: ContextPrepareRequest, signal?: AbortSignal): Promise<PreparedContext> {
  const response = await sendHostCommand(
    hostCommand(binding, "athanor.context.prepare", "context", { context_prepare: request }),
    new Set(["athanor.context.prepared"]), signal, AUTOMATIC_CONTEXT_IO_TIMEOUT_MS,
  );
  const result = response.result as PreparedContext;
  if (!result || !Array.isArray(result.turns) || typeof result.replayed !== "boolean") {
    throw new HostUnavailable("Native context response omitted its prepared turns");
  }
  if (result.lessonRules !== undefined && !Array.isArray(result.lessonRules)) {
    throw new HostUnavailable("Native context response carries invalid lesson rules");
  }

  if (result.system_prompt_appendix !== undefined && result.system_prompt_appendix !== null) {
    const appendix = result.system_prompt_appendix as Record<string, unknown>;

    if (
      typeof appendix !== "object"
      || Array.isArray(appendix)
      || typeof appendix.text !== "string"
      || typeof appendix.hash !== "string"
      || typeof appendix.mode !== "string"
    ) {
      throw new HostUnavailable("Native context response carries an invalid system_prompt_appendix");
    }
  }

  if (result.turn_message !== undefined && result.turn_message !== null) {
    const turnMessage = result.turn_message as Record<string, unknown>;

    if (
      typeof turnMessage !== "object"
      || Array.isArray(turnMessage)
      || typeof turnMessage.text !== "string"
      || typeof turnMessage.hash !== "string"
      || (turnMessage.customType !== undefined && typeof turnMessage.customType !== "string")
    ) {
      throw new HostUnavailable("Native context response carries an invalid turn_message");
    }
  }

  for (const turn of result.turns) {
    if (!request.visibleTurnIds.includes(turn.turnId) || !Array.isArray(turn.blocks)) {
      throw new HostUnavailable("Native context response carries an unknown turn");
    }
    for (const block of turn.blocks) {
      if (!Object.hasOwn(CONTEXT_BLOCK_TYPES, block.kind) || typeof block.content !== "string") {
        throw new HostUnavailable("Native context response carries an invalid block");
      }
    }
  }
  return result;
}

export type RecallViewport = {
  keptCandidates: unknown[];
  suppressions: Array<{ identity: string; reason: string }>;
  diagnostics: { kept: number; suppressed: number; reasons: Record<string, number> };
  presentation: Record<string, any>;
};

export async function applyRecallViewport(binding: HostBinding, result: Record<string, unknown>, mode: "automatic" | "manual", idempotencyKey?: string, signal?: AbortSignal): Promise<RecallViewport> {
  const response = await sendHostCommand(
    hostCommand(binding, "athanor.context.viewport", "context", { recall_result: result, context_viewport_mode: mode }, idempotencyKey),
    new Set(["athanor.context.viewported"]), signal,
  );
  return response.result as RecallViewport;
}
