export const ADAPTER_API_VERSION = 1;

// The Athanor — OMP adapter entrypoint.
//
// This file stays where OMP config expects it. The implementation is split into
// shaped modules under ./house-proof/ so this door only wires hooks.

import {
  kittenLineageDisabled,
  kittenLifecycleJoinKey,
  noteKittenLifecycle,
  noteKittenProgress,
} from "./kitten-lineage.ts";
import { HostRefused, hostSessionIdentity } from "./house-proof/host.ts";
import { installGuDelivery } from "./house-proof/swarm-delivery/index.ts";
import {
  adoptTopLevelSession,
  registerTopLevelSession,
  retireTopLevelSession,
  topLevelSession,
} from "./house-proof/top-level-session-fence.ts";
import { responseDigest, settlePresence } from "./house-proof/presence.ts";
import { logConversationWindow, type ConversationCapture } from "./house-proof/conversation-log.ts";
import { isSubagentSessionContext, setGigaEnablement, settleGigaCapture } from "./giga.ts";
import { automaticRecallAllowed, registerSubagentRecallProtocol } from "./house-proof/recall.ts";
import { installWorkerLifecycle, isWorkerSession, workerTaskOrigins } from "./house-proof/worker-lifecycle.ts";
import { installParentLessons } from "./house-proof/parent-lessons.ts";
import { ASIDE_ENTRY, installAsideBridge, sideRequest } from "./house-proof/aside/index.ts";
import { asideHistory, belongsTo } from "./house-proof/aside/history.ts";
import { announceRedWatch } from "./house-proof/omp-watch.ts";
import {
  noteHallwayKnockTurnEnd,
  noteHallwayKnockTurnStart,
  startHallwayKnockDoorman,
  stopHallwayKnockDoorman,
} from "./house-proof/knock.ts";
import {
  noteChatMessageStart,
  noteChatMessageEnd,
  noteChatMessageUpdate,
  noteChatToolEnd,
  noteChatToolStart,
  noteChatTurnEnd,
  startChatDoorman,
  stopChatDoorman,
} from "./house-proof/chat.ts";
import {
  applyPromptDirectives,
  requireRoomBinding,
  requireRoomContext,
  roomBinding,
} from "./house-proof/room.ts";
import { installPortableSession, onAttachmentChanged } from "./house-proof/session.ts";
import { installOrihon } from "./house-proof/orihon/index.ts";
import { installOrihonTurns } from "./house-proof/orihon/turn.ts";
import { conversationText, messageText } from "./house-proof/text.ts";
import { currentTurnOrigin, turnKeysByMessage } from "./house-proof/turn-origin.ts";
import { registerSolarisaelTools } from "./house-proof/tools.ts";
import {
  blockLessonRefusal,
  capturedAgentSession,
  installLessonTtsrBridge,
  recordNativeFires,
  releaseLessonTtsrSession,
  syncLessonTtsr,
  contextLessonManagerAvailable,
} from "./house-proof/lesson-ttsr.ts";
import { boatLineTokens, installBoatDoor } from "./house-proof/boat-door.ts";
import { MODE_COMMANDS } from "./house-proof/mode-door.ts";
import {
  contextBlockKind,
  modelContextWindow,
  ompCompactionThreshold,
  planContextLessons,
  prepareContext,
  readLegacyContextProposal,
  type ContextBlockKind,
} from "./house-proof/context.ts";
import {
  appendSystemPromptAppendix,
  attachProviderPayloadTurnMessage,
  cachedSystemPromptAppendix,
  clearActivePreparedTurn,
  clearIdleTurnMessage,
  ensureProviderPayloadAppendix,
  invalidateSessionContext,
  isAdvisorPayload,
  isCompactionSummarizerPayload,
  isTurnPrepared,
  markIdleTurnMessageDelivered,
  markTurnPrepared,
  parseDoorPrompt,
  pendingIdleTurnMessage,
  recordPreparedContext,
  stageIdleTurnMessage,
  takeTurnMessage,
  type TurnMessagePayload,
} from "./house-proof/session-context.ts";
import { installSemanticJudgmentShadow } from "./house-proof/semantic-judgment.ts";
import { resolveJudgmentCredential } from "./house-proof/judgment-host.ts";
export {
  scoreToolCallShadow,
  scoreCompletedDraftShadow,
  selectSemanticRoute,
  SEMANTIC_SCORE_SCHEMA_VERSION,
  SEMANTIC_SHADOW_THRESHOLDS,
  SEMANTIC_THRESHOLD_POLICY,
  type SemanticJudge,
  type SemanticReceipt,
  type SemanticCoverage,
  type SemanticDisposition,
} from "./house-proof/semantic-judgment.ts";
import { AUTOMATIC_CONTEXT_IO_TIMEOUT_MS } from "./house-proof/constants.ts";
import { showHouseContextFeedback } from "./house-proof/feedback.ts";
import {
  activeProjectFromEvidence,
  RecallPolicyHostClient,
  toolEvidenceRevision,
  TOOL_EVIDENCE_EPOCH,
  isMutateTool,
  markToolEvidence,
  mutateToolPaths,
} from "./house-proof/recall-policy.ts";
import {
  closeInsulaWriter,
  endInsulaSpan,
  insulaErrorClass,
  insulaToolOperation,
  noteInsulaProviderRequestId,
  recordInsulaPoint,
  startInsulaSpan,
  type InsulaOutcome,
  type InsulaSpan,
} from "./house-proof/insula.ts";
import { showInsulaCockpit } from "./house-proof/vitals.ts";
import { registerRowRenderers } from "./house-proof/row-renderers/index.ts";


type AutomaticContextBudgetResult<T> =
  | { status: "settled"; value: T }
  | { status: "failed"; error: unknown }
  | { status: "timeout" };
type AutomaticContextWork<T> =
  | Promise<T>
  | ((signal: AbortSignal, deadline: number) => Promise<T>);

export async function settleAutomaticContextWithinBudget<T>(
  work: AutomaticContextWork<T>,
  timeoutMs = AUTOMATIC_CONTEXT_IO_TIMEOUT_MS,
): Promise<AutomaticContextBudgetResult<T>> {
  const controller = new AbortController();
  const deadline = Date.now() + timeoutMs;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let timedOut = false;
  const timeout = new Promise<AutomaticContextBudgetResult<T>>((resolve) => {
    timer = setTimeout(() => {
      timedOut = true;
      controller.abort();
      resolve({ status: "timeout" });
    }, timeoutMs);
  });
  let started: Promise<T>;
  try {
    started = typeof work === "function"
      ? work(controller.signal, deadline)
      : work;
  } catch (error) {
    if (timer) clearTimeout(timer);
    return { status: "failed", error };
  }
  const observed = Promise.resolve(started).then<AutomaticContextBudgetResult<T>>(
    (value) => ({ status: "settled", value }),
    (error) => ({ status: "failed", error }),
  );
  const result = await Promise.race([observed, timeout]);
  if (timer) clearTimeout(timer);
  if (timedOut && result.status !== "timeout") return { status: "timeout" };
  return result;
}

const modelDefaultsApplied = new Set();
// Progress join keys seen, for lifecycle diagnostics only.
const kittenProgressSeen = new Set<string>();
const pendingPresenceContracts = new Map<
  string,
  { contractId: string; directiveIds: string[]; nonemptyGuardId: string | null }
>();
// Insula correlation. The main turn lifecycle opens one provider request per
// room and session; side-stream provider hooks carry no turn event and never
// enter this map. Tool spans hang from the request that asked for them. Both
// maps are bounded: a lost correlation costs a parent link and nothing else.
type InsulaSettlement = {
  outcomeClass: InsulaOutcome;
  errorClass: string | null;
  durationUs: number | null;
  tokensIn: number;
  tokensOut: number;
  // Cache buckets ride bytesIn/bytesOut on the usage point: tokensIn stays the
  // full input so older vitals rows keep comparing, and price needs the split.
  cacheRead: number;
  cacheWrite: number;
};

const insulaRequestSpans = new Map<string, InsulaSpan>();
const insulaToolSpans = new Map<string, InsulaSpan>();
// The last settled request per room+session, kept so the next turn's verdict
// can hang from the request it judges and join that request's usage point.
export type SettledInsulaRequest = Pick<InsulaSpan, "room" | "traceId" | "spanId" | "providerRequestId">;
const lastSettledInsulaRequests = new Map<string, SettledInsulaRequest>();

const INSULA_STOP_REASONS: Record<string, { outcomeClass: InsulaOutcome; errorClass: string | null }> = {
  stop: { outcomeClass: "ok", errorClass: null },
  toolUse: { outcomeClass: "ok", errorClass: null },
  length: { outcomeClass: "degraded", errorClass: "max_tokens" },
  error: { outcomeClass: "error", errorClass: "provider_error" },
  aborted: { outcomeClass: "cancelled", errorClass: "provider_aborted" },
};

function insulaToolKey(room: string, session: string, toolCallId: string): string {
  return `${room}\0${session}\0${toolCallId}`;
}

function insulaRequestKey(room: string, session: string): string {
  return `${room}:${session}`;
}

function insulaSessionBinding(ctx: any): { room: string; session: string } {
  const { binding } = requireRoomBinding(ctx);
  return { room: binding.room, session: binding.session };
}

/**
 * Read the finalized assistant's own normalized usage. Buckets are summed as
 * the provider reported them and never estimated from text, so an unmetered
 * response stays honestly empty instead of becoming a guess.
 */
function insulaAssistantSettlement(message: any): InsulaSettlement | null {
  if (message?.role !== "assistant") return null;
  const mapped = INSULA_STOP_REASONS[String(message?.stopReason ?? "")]
    ?? { outcomeClass: "unknown" as InsulaOutcome, errorClass: "provider_stop_unknown" };
  const usage = message?.usage;
  const bucket = (value: unknown): number =>
    typeof value === "number" && Number.isFinite(value) && value > 0 ? value : 0;
  const durationMs = typeof message?.duration === "number" && Number.isFinite(message.duration)
    ? Math.max(0, message.duration)
    : null;
  return {
    outcomeClass: mapped.outcomeClass,
    errorClass: mapped.errorClass,
    durationUs: durationMs === null ? null : durationMs * 1_000,
    tokensIn: bucket(usage?.input) + bucket(usage?.cacheRead) + bucket(usage?.cacheWrite),
    tokensOut: bucket(usage?.output),
    cacheRead: bucket(usage?.cacheRead),
    cacheWrite: bucket(usage?.cacheWrite),
  };
}

/**
 * Settle the open provider request once and account for its usage. The span is
 * removed before it ends, which is what makes a repeated settlement — a second
 * turn_end, or agent_end after turn_end — emit nothing at all.
 */
function settleInsulaRequest(
  key: string,
  outcomeClass: InsulaOutcome,
  errorClass: string | null,
  usage: InsulaSettlement | null = null,
): void {
  const span = insulaRequestSpans.get(key);
  if (!span) return;
  insulaRequestSpans.delete(key);
  endInsulaSpan(span, outcomeClass, errorClass, usage?.durationUs ?? null);
  lastSettledInsulaRequests.set(key, {
    room: span.room,
    traceId: span.traceId,
    spanId: span.spanId,
    providerRequestId: span.providerRequestId,
  });
  trimOldestMap(lastSettledInsulaRequests, 256);
  const measured = usage && (usage.tokensIn > 0 || usage.tokensOut > 0) ? usage : null;
  // One usage point per settled request, always. Unmetered usage is a degraded
  // point rather than a zero-token ok one, so Vitals can tell "nothing was
  // reported" apart from "zero was reported".
  recordInsulaPoint({
    room: span.room,
    operation: "provider_usage",
    traceId: span.traceId,
    parentSpanId: span.spanId,
    providerRequestId: span.providerRequestId,
    outcomeClass: measured ? "ok" : "degraded",
    errorClass: measured ? null : "usage_unavailable",
    tokensIn: measured?.tokensIn ?? 0,
    tokensOut: measured?.tokensOut ?? 0,
    bytesIn: measured?.cacheRead ?? 0,
    bytesOut: measured?.cacheWrite ?? 0,
    scope: span.providerRequestId ? "provider_request" : "trace_span",
  });
}


function pruneInsulaRoomKeys(roomPrefix: string, current: string): void {
  for (const key of [...insulaRequestSpans.keys()]) {
    if (!key.startsWith(roomPrefix) || key === current) continue;
    settleInsulaRequest(key, "cancelled", "session_switch");
  }
}

function openInsulaRequest(room: string, session: string, replacementError: string): void {
  const key = insulaRequestKey(room, session);
  settleInsulaRequest(key, "cancelled", replacementError);
  const span = startInsulaSpan({ room, operation: "provider_request" });
  if (!span) return;
  insulaRequestSpans.set(key, span);
  trimOldestMap(insulaRequestSpans, 256);
}

function retireInsulaSession(room: string, session: string): void {
  const request = insulaRequestKey(room, session);
  settleInsulaRequest(request, "cancelled", "session_shutdown");
  const toolPrefix = `${room}\0${session}\0`;
  for (const [key, span] of insulaToolSpans) {
    if (!key.startsWith(toolPrefix)) continue;
    endInsulaSpan(span, "cancelled", "session_shutdown");
    insulaToolSpans.delete(key);
  }
}

function retireStaleInsulaSessions(room: string, session: string): void {
  const roomRequestPrefix = `${room}:`;
  const currentRequest = insulaRequestKey(room, session);
  pruneInsulaRoomKeys(roomRequestPrefix, currentRequest);
  const roomToolPrefix = `${room}\0`;
  const currentToolPrefix = `${room}\0${session}\0`;
  for (const [key, span] of insulaToolSpans) {
    if (!key.startsWith(roomToolPrefix) || key.startsWith(currentToolPrefix)) continue;
    endInsulaSpan(span, "cancelled", "session_switch");
    insulaToolSpans.delete(key);
  }
}

function retireAllInsulaSpans(): void {
  for (const key of [...insulaRequestSpans.keys()]) settleInsulaRequest(key, "cancelled", "shutdown");
  for (const span of insulaToolSpans.values()) endInsulaSpan(span, "cancelled", "shutdown");
  insulaToolSpans.clear();
}

function trimOldestMap<K, V>(map: Map<K, V>, limit: number): void {
  if (map.size <= limit) return;
  const oldest = map.keys().next();
  if (!oldest.done) map.delete(oldest.value);
}


// before_agent_start prompt per room+session, held for one turn only.
const activeTurnPrompts = new Map<string, string>();

function activeTurnPromptKey(room: string, session: string): string {
  return `${room}\0${session}`;
}

function isSubagentContext(ctx: any): boolean {
  return ctx?.agent?.kind === "sub" || Boolean(ctx?.agent?.parentId) || isWorkerSession(ctx);
}

function readSessionMessages(ctx: any): any[] {
  try {
    const built = ctx?.sessionManager?.buildSessionContext?.();

    return Array.isArray(built?.messages) ? built.messages : [];
  } catch {
    return [];
  }
}

function resolveBeforeAgentStartTurn(ctx: any, prompt: string): {
  messages: any[];
  origin: { message: any; native: boolean };
  turnKeys: Map<any, string>;
  turnId: string;
} | null {
  if (!prompt.trim()) return null;

  const priorMessages = readSessionMessages(ctx);
  const existing = currentTurnOrigin(priorMessages, prompt);

  if (existing) {
    const turnKeys = turnKeysByMessage(priorMessages);
    const turnId = turnKeys.get(existing.message);

    if (turnId) return { messages: priorMessages, origin: existing, turnKeys, turnId };
  }

  if (prompt.startsWith("<athanor-attention>\n")) {
    const door = parseDoorPrompt(prompt);

    if (!door) return null;

    const syntheticDoor = {
      role: "custom",
      customType: door.customType,
      content: prompt,
      display: false,
      attribution: "agent",
      details: { [door.field]: door.id },
      timestamp: Date.now(),
    };
    const messages = [...priorMessages, syntheticDoor];
    const turnKeys = turnKeysByMessage(messages);

    return { messages, origin: { message: syntheticDoor, native: false }, turnKeys, turnId: door.turnId };
  }

  const incoming = {
    role: "user",
    content: [{ type: "text", text: prompt }],
    attribution: "user",
    timestamp: Date.now(),
  };
  const messages = [...priorMessages, incoming];
  const turnKeys = turnKeysByMessage(messages);
  const turnId = turnKeys.get(incoming);

  if (!turnId) return null;

  return { messages, origin: { message: incoming, native: true }, turnKeys, turnId };
}

function trimOldestSet<T>(set: Set<T>, limit: number): void {
  if (set.size <= limit) return;
  const oldest = set.values().next();
  if (!oldest.done) set.delete(oldest.value);
}

const adoptedContextSessions = new Set<string>();



// The loader hands the entry the release it actually loaded, so a session can
// report loadedRelease as derived state instead of re-resolving the pointer.
export default function solarisaelHouseProof(pi, release) {
  pi.setLabel("The Athanor");
  void registerRowRenderers(pi, release?.tui);
  // First, so every later session hook resolves the conversation's restored
  // home instead of racing its attachment.
  installPortableSession(pi, release);
  const orihon = installOrihon(pi);
  const bindAside = installAsideBridge(pi);
  let detachAside: (() => void) | undefined;
  registerSubagentRecallProtocol(pi);
  const lessonTtsrInstallWarning = installLessonTtsrBridge(pi);
  const semanticJudgmentShadow = installSemanticJudgmentShadow(pi);
  const contextReceipts = new Map<string, Record<string, unknown>>();
  // Semantic shadow coverage is local; automatic Recall reranking is separately policy-gated.
  pi.registerCommand?.("jev-shadow", {
    description: "Show local Jev shadow coverage for this session",
    handler: (_args, ctx) => {
      ctx.ui.notify(`The Athanor · Jev shadow coverage (read-only session stats):\n${JSON.stringify(semanticJudgmentShadow.getCoverage(), null, 2)}`, "info");
    },
  });
  pi.registerCommand?.("jev-recall", {
    description: "Show the last observed completed Jev Recall calls for this native room and Host lifetime",
    handler: (_args, ctx) => {
      const { binding } = requireRoomBinding(ctx);
      const receipt = contextReceipts.get(`${binding.room}:${binding.session}:recall`) ?? null;
      ctx.ui.notify(
        receipt
          ? `The Athanor · Jev Recall receipt (latest completed call):\n${JSON.stringify(receipt, null, 2)}`
          : "The Athanor · Jev Recall: no completed Recall receipt in this session yet. Send a turn to observe one.",
        "info",
      );
    },
  });
  pi.registerCommand?.("jev-lessons", {
    description: "Show the last observed completed Jev lesson calls for this native room and Host lifetime",
    handler: (_args, ctx) => {
      const { binding } = requireRoomBinding(ctx);
      const receipt = contextReceipts.get(`${binding.room}:${binding.session}:lessons`) ?? null;
      ctx.ui.notify(
        receipt
          ? `The Athanor · Jev lessons receipt (latest completed call):\n${JSON.stringify(receipt, null, 2)}`
          : "The Athanor · Jev lessons: no completed lesson receipt in this session yet. Send a turn to observe one.",
        "info",
      );
    },
  });
  pi.registerCommand?.("insula", {
    description: "Show the Host's Insula Vitals for the last 15m, 1h, or 24h",
    handler: (args, ctx) => showInsulaCockpit(args, ctx),
  });
  for (const [word, mode] of Object.entries(MODE_COMMANDS)) {
    pi.registerCommand?.(word, {
      description: `Set the room's Recall mode to ${mode} for this session`,
      handler: async (_args, ctx) => {
        const { binding } = requireRoomBinding(ctx);
        try {
          await new RecallPolicyHostClient(binding).setRequestedMode(mode, `${Date.now()}:command:${word}`);
          const next = mode === "auto" ? "Mode resolves automatically each turn." : "Run /warrior to hand mode choice back to auto.";
          ctx.ui.notify(`The Athanor · Recall: /${word} set mode to ${mode} for this session. ${next}`, "info");
        } catch (error) {
          ctx.ui.notify(`The Athanor · Recall: /${word} was not applied (${error instanceof Error ? error.message : String(error)}). Check that the Host is running and retry /${word}.`, "warning");
        }
      },
    });
  }
  // Only the room's top-level session casts a boat before its handoff; workers keep OMP's document.
  installBoatDoor(pi, {
    session: (ctx) => {
      ctx.getContextUsage?.();
      return capturedAgentSession(String(ctx.sessionManager?.getSessionId?.() ?? ""));
    },
    // An ordinary session, or a selected home that is unreachable, never
    // holds the boat door; the latter already refuses its turns.
    isTopLevel: (ctx) => {
      try {
        const resolved = roomBinding(ctx);
        return Boolean(resolved) && resolved!.binding.session === topLevelSession(resolved!.binding.room);
      } catch {
        return false;
      }
    },
    tokensOverBoatLine: async (ctx) => {
      const usage = ctx.getContextUsage?.();
      if (!usage?.tokens || !usage.contextWindow) return undefined;
      let resolved: ReturnType<typeof roomBinding> = null;
      try {
        resolved = roomBinding(ctx);
      } catch {
        return undefined;
      }
      if (!resolved) return undefined;

      const threshold = await ompCompactionThreshold(ctx);

      if (threshold === undefined) return undefined;

      return usage.tokens - await boatLineTokens(resolved.binding, usage.contextWindow, threshold);
    },
    room: (ctx) => {
      const { spirit, effectiveRoomDir, houseDir } = requireRoomContext(ctx);
      return { dir: effectiveRoomDir, houseDir, spirit };
    },
  });
  // The binding this session runtime currently holds the room with. A switch
  // to another conversation (attached elsewhere, or ordinary) retires it, so
  // a doorman of the previous conversation can never answer into this one.
  let heldBinding: { room: string; spirit: string; session: string } | null = null;
  const releaseHeldBinding = async () => {
    detachAside?.();
    detachAside = undefined;
    const held = heldBinding;
    heldBinding = null;

    if (!held) return;

    const key = activeTurnPromptKey(held.room, held.session);

    activeTurnPrompts.delete(key);
    invalidateSessionContext(key);
    retireInsulaSession(held.room, held.session);
    retireTopLevelSession(held.room, held.session);
    await stopHallwayKnockDoorman(held);
    stopChatDoorman(held);
  };
  const showReadyFeedback = async (_event, ctx) => {
    let resolved: ReturnType<typeof roomBinding> = null;
    try {
      resolved = roomBinding(ctx);
    } catch (error) {
      // The selected home is unreachable; session.ts already showed why and
      // refuses execution. No doorman runs for a home this session cannot reach.
      if (!isWorkerSession(ctx)) await releaseHeldBinding();
      return;
    }
    // An ordinary harness session holds no room.
    if (!resolved) {
      if (!isWorkerSession(ctx)) await releaseHeldBinding();
      return;
    }
    const { binding } = resolved;
    const { room, spirit } = binding;
    // A worker never holds the room: no top-level adoption, Bell doorman, or
    // chat doorman, so no later path can mistake it for the room's spirit.
    if (isWorkerSession(ctx)) return;
    if (heldBinding && (heldBinding.room !== room || heldBinding.session !== binding.session)) {
      await releaseHeldBinding();
    }
    heldBinding = binding;
    // Non-worker sessions share session_start too, so first-wins adoption
    // protects the current top-level holder. Only an explicit session switch
    // replaces it.
    adoptTopLevelSession(room, binding.session);
    detachAside?.();
    detachAside = undefined;

    if (bindAside && topLevelSession(room) === binding.session && process.env.ATHANOR_REPLAY_MODE !== "1") {
      detachAside = bindAside(ctx.sessionManager, {
        binding,
        current: () => topLevelSession(room) === binding.session && belongsTo(roomBinding(ctx)?.binding, binding),
        save: (question, answer, conversationKey) => pi.appendEntry(ASIDE_ENTRY, { ...binding, question, answer, conversationKey }),
      });
    }

    showHouseContextFeedback(ctx, { room, spirit, activities: [] });
    startHallwayKnockDoorman(pi, ctx, binding);
    startChatDoorman(pi, ctx, binding);
    if (topLevelSession(room) === binding.session && !isSubagentSessionContext(ctx)) announceRedWatch(pi, binding.session, undefined, ctx);
    if (topLevelSession(room) === binding.session && !isSubagentSessionContext(ctx) && process.env.ATHANOR_REPLAY_MODE !== "1") {
      try {
        const status = await setGigaEnablement(binding, {
          gigaEnabled: process.env.ATHANOR_GIGA_ENABLED === "1",
          hippocampusEnabled: process.env.ATHANOR_HIPPOCAMPUS_ENABLED === "1",
          replayMode: false,
        }, { context: ctx });
        if (status.classifier_unavailable) {
          ctx.ui?.notify?.(`The Athanor · GIGA: classification is unavailable (${status.classifier_unavailable}). Turns still capture; check the classifier model or credentials to resume.`, "warning");
        }
      } catch {
        ctx.ui?.notify?.("The Athanor · GIGA: enablement could not reach the Host. The session continues without GIGA; check that the Host is running.", "warning");
      }
    }
  };
  // A `/spirit` attach or detach changes the room this conversation holds
  // without a harness session event; session.ts announces it here.
  onAttachmentChanged(pi, (ctx) => showReadyFeedback(undefined, ctx));
  pi.on("session_start", showReadyFeedback);
  const adoptSwitchedSession = async (event, ctx) => {
    let resolved: ReturnType<typeof roomBinding> = null;
    try {
      resolved = roomBinding(ctx);
    } catch {
      resolved = null;
    }
    if (resolved && !isWorkerSession(ctx)) {
      const { room, session } = resolved.binding;
      if (heldBinding && (heldBinding.room !== room || heldBinding.session !== session)) {
        await releaseHeldBinding();
      }
      const key = activeTurnPromptKey(room, session);

      activeTurnPrompts.delete(key);
      invalidateSessionContext(key);
      retireStaleInsulaSessions(room, session);
      registerTopLevelSession(room, session);
    }
    return showReadyFeedback(event, ctx);
  };
  pi.on("session_switch", adoptSwitchedSession);
  pi.on("session_branch", adoptSwitchedSession);
  pi.on("session_tree", adoptSwitchedSession);
  pi.on("session_shutdown", async (_event, ctx) => {
    let session = "";
    try {
      session = hostSessionIdentity(ctx);
    } catch {
      session = "";
    }
    if (session) releaseLessonTtsrSession(session);
    if (isWorkerSession(ctx)) {
      let resolved: ReturnType<typeof roomBinding> = null;
      try {
        resolved = roomBinding(ctx);
      } catch {
        resolved = null;
      }
      if (resolved) {
        const key = activeTurnPromptKey(resolved.binding.room, resolved.binding.session);

        activeTurnPrompts.delete(key);
        invalidateSessionContext(key);
        retireInsulaSession(resolved.binding.room, resolved.binding.session);
      }
      return;
    }
    await releaseHeldBinding();
  });

  const runAutomaticContext = async (input: {
    ctx: any;
    messages: any[];
    origin: { message: any; native: boolean };
    turnKeys: Map<any, string>;
    turnId: string;
    prompt: string;
    turnMessageDelivery: "before_agent_start" | "provider_backstop" | "none";
  }): Promise<{ turnMessage?: TurnMessagePayload } | undefined> => {
    const { ctx, messages, origin, turnKeys, turnId, prompt, turnMessageDelivery } = input;
    let contextSettlementKey: string | undefined;

    const result = await settleAutomaticContextWithinBudget(async (signal, deadline) => {
      const resolvedRoom = roomBinding(ctx);

      // An ordinary harness session receives no House context.
      if (!resolvedRoom) return undefined;

      const initial = resolvedRoom.context;
      const session = resolvedRoom.binding.session;
      const capabilities = {
        automaticRecall: automaticRecallAllowed(ctx) && process.env.ATHANOR_DISABLE_AUTO_RECALL !== "1",
        topLevel: topLevelSession(initial.room) === session && ctx?.agent?.kind !== "sub" && !ctx?.agent?.parentId,
      };

      if (capabilities.topLevel) contextSettlementKey = activeTurnPromptKey(initial.room, session);

      const nativeUser = Boolean(origin.native) && capabilities.topLevel;
      const visibleTurnIds = [...turnKeys.values()];
      const visibleTurns = new Set(visibleTurnIds);
      // A worker keeps only its task-relevant lessons from this hook. Room
      // state, doormen, model defaults, the room conversation log, and room
      // context are the room spirit's; the worker lifecycle hook owns the
      // worker's own wake and request gate.
      const worker = isWorkerSession(ctx);
      const warnings: string[] = [];
      const activities: string[] = [];

      let houseState = null;

      if (!worker) {
        try {
          houseState = await applyPromptDirectives(ctx, prompt, nativeUser, signal);
        } catch {
          warnings.push("room state maintenance degraded");
        }
      }

      // Room state maintenance may have renamed the embodied spirit or operator.
      const { room, spirit, operator, effectiveRoomDir } = requireRoomContext(ctx);
      const binding = { room, spirit, session };

      if (!worker) {
        startChatDoorman(pi, ctx, binding);
        startHallwayKnockDoorman(pi, ctx, binding);
      }

      const modelDefault = houseState?.modelDefault;
      const modelKey = `${room}:${ctx.cwd || effectiveRoomDir}:${modelDefault?.model || ""}`;

      if (modelDefault?.enabled && modelDefault.model && !modelDefaultsApplied.has(modelKey) && typeof pi.setModel === "function") {
        try {
          if (ctx.models?.resolve?.(modelDefault.model)) {
            await pi.setModel(modelDefault.model);
            modelDefaultsApplied.add(modelKey);
            activities.push(`model default ${modelDefault.model}`);
          } else {
            warnings.push(`model default unavailable: ${modelDefault.model}`);
          }
        } catch {
          warnings.push(`model default failed: ${modelDefault.model}`);
        }
      }

      const activeProject = activeProjectFromEvidence(binding);
      const plan = await planContextLessons(binding, {
        turnId, activeProject, managerAvailable: contextLessonManagerAvailable(ctx), deadline, nativeUser, capabilities,
      }, signal);
      const planned = syncLessonTtsr({ ctx, plan });

      if (worker) return undefined;

      let conversation: ConversationCapture | null = null;

      try {
        conversation = await logConversationWindow(binding, effectiveRoomDir, ctx, messages, "context",
          houseState?.operator || operator, houseState?.embodiedSpirit || spirit, process.env.ATHANOR_REPLAY_MODE !== "1");
        const gigaWarning = settleGigaCapture(binding, ctx, conversation.giga);

        if (gigaWarning) warnings.push(gigaWarning);
      } catch {
        warnings.push("conversation capture degraded");
      }

      const memoSessionKey = `${room}:${session}`;
      const legacy = adoptedContextSessions.has(memoSessionKey)
        ? { status: "absent" as const } : readLegacyContextProposal(effectiveRoomDir, memoSessionKey, visibleTurns);
      const priorPresence = [...messages].reverse().find((message) =>
        message?.customType === "athanor-presence-context" && typeof message?.details?.frameId === "string");
      const existingBlockKinds = messages.map((message) => contextBlockKind(message?.customType))
        .filter((kind): kind is ContextBlockKind => kind !== undefined);
      const previousRequest = lastSettledInsulaRequests.get(insulaRequestKey(room, session));
      const contextCharacters = messages.reduce((sum, message) => sum + messageText(message).length, 0);
      const prepared = await prepareContext(binding, {
        turnId, prompt, nativeUser, visibleTurnIds,
        previousRequest: previousRequest ? {
          traceId: previousRequest.traceId,
          spanId: previousRequest.spanId,
          providerRequestId: previousRequest.providerRequestId ?? null,
        } : null,
        history: messages.flatMap((message) => {
          const kind = message?.role === "user" ? "user" : message?.role === "assistant" ? "assistant" : turnKeys.has(message) ? "generated" : null;
          return kind ? [{ kind, text: conversationText(message), turnId: turnKeys.get(message) ?? null }] : [];
        }),
        existingBlockKinds,
        contextCharacters,
        ...modelContextWindow(ctx.model, await ompCompactionThreshold(ctx)),
        userTurnOrdinal: messages.filter((message) => message?.role === "user").length,
        freshConversation: conversation?.fresh === true,
        activeProject,
        toolEvidenceRevision: toolEvidenceRevision(binding),
        toolEvidenceEpoch: TOOL_EVIDENCE_EPOCH,
        capabilities,
        planToken: plan.token,
        credential: plan.requiresCredential ? await resolveJudgmentCredential(ctx, binding, signal) : undefined,
        legacyMemo: legacy.status === "ready" ? legacy.memo : null,
        legacyRejection: legacy.status === "rejected" ? legacy.reason : null,
        recallTelemetryOverride: process.env.ATHANOR_RECALL_TELEMETRY,
        priorPresence: priorPresence ? {
          frameId: priorPresence.details.frameId,
          frameRendered: String(priorPresence.details.frameRendered ?? ""),
        } : null,
        deliverTurnMessage: turnMessageDelivery !== "none",
      }, signal);

      if (signal.aborted) return undefined;

      const synced = prepared.lessonRules === undefined
        ? planned
        : syncLessonTtsr({ ctx, plan: { rules: prepared.lessonRules, warnings: plan.warnings } });

      warnings.push(...synced.warnings);
      if (lessonTtsrInstallWarning) warnings.push(lessonTtsrInstallWarning);
      if (synced.active > 0) activities.push(`${synced.active} native lesson guards`);

      if (prepared.nativeOwned) {
        adoptedContextSessions.add(memoSessionKey);
        trimOldestSet(adoptedContextSessions, 128);
      }

      const settlementKey = activeTurnPromptKey(room, session);

      if (prepared.presenceSettlement) {
        pendingPresenceContracts.set(settlementKey, prepared.presenceSettlement);
      } else {
        pendingPresenceContracts.delete(settlementKey);
      }

      const { appendix, appendixChanged } = recordPreparedContext(settlementKey, prepared);
      let turnMessage: TurnMessagePayload | undefined;

      if (turnMessageDelivery === "before_agent_start") {
        turnMessage = takeTurnMessage(settlementKey, prepared.turn_message);
      } else if (turnMessageDelivery === "provider_backstop") {
        stageIdleTurnMessage(settlementKey, prepared.turn_message);
      }

      markTurnPrepared(settlementKey, prompt, turnId);

      for (const [grant, coverage] of Object.entries(prepared.coverage ?? {})) {
        contextReceipts.set(`${memoSessionKey}:${grant}`, coverage);
      }

      trimOldestMap(contextReceipts, 256);

      if (prepared.invalidationReason) warnings.push(`Context rebuilt: ${prepared.invalidationReason}`);
      if (prepared.adoptionRejection) warnings.push(`Legacy context adoption refused: ${prepared.adoptionRejection}; source file retained`);

      showHouseContextFeedback(ctx, { room, spirit, activities: [...activities, ...prepared.activities], warnings: [...warnings, ...prepared.warnings] });

      if (!prepared.replayed) {
        if (appendix && appendixChanged) {
          recordInsulaPoint({
            room,
            operation: "injection.system_prompt_appendix",
            outcomeClass: "ok",
            bytesIn: contextCharacters,
            bytesOut: appendix.text.length,
          });
        }

        if (turnMessage) {
          recordInsulaPoint({
            room,
            operation: "injection.turn_message",
            outcomeClass: "ok",
            bytesIn: contextCharacters,
            bytesOut: turnMessage.content.length,
          });
        }
      }

      return { turnMessage };
    });

    if (result.status === "settled") return result.value;

    const contextFailure = result.status === "timeout"
      ? "timed out"
      : result.error instanceof Error ? result.error.message : String(result.error);

    console.warn(result.status === "timeout"
      ? "[athanor] Automatic context timed out"
      : `[athanor] Automatic context unavailable: ${result.error instanceof Error ? result.error.stack ?? result.error.message : String(result.error)}`);

    if (!isWorkerSession(ctx)) {
      ctx.ui?.notify?.(
        `The Athanor · Context: automatic House context ${result.status === "timeout" ? "timed out" : `failed (${contextFailure})`} for this turn. The turn continues without automatic Recall or Presence; check that the Host is running if this repeats.`,
        "warning",
      );
      showHouseContextFeedback(ctx, {
        activities: [],
        warnings: [`automatic context ${result.status === "timeout" ? "timed out" : "unavailable"}`],
      });
    }

    if (contextSettlementKey) pendingPresenceContracts.delete(contextSettlementKey);

    return undefined;
  };

  // Channel 1 (systemPrompt) and Channel 2 (persisted turn_message).
  // OMP emits before_agent_start for native prompts and queued door batches;
  // idle agent-initiated wakes bypass it and fall back to context +
  // before_provider_request below.
  pi.on("before_agent_start", async (event, ctx) => {
    if (event?.reason === "revive") return undefined;

    let resolved: ReturnType<typeof roomBinding> = null;

    try {
      resolved = roomBinding(ctx);
    } catch {
      return undefined;
    }

    if (!resolved) return undefined;

    const key = activeTurnPromptKey(resolved.binding.room, resolved.binding.session);
    const prompt = typeof event?.prompt === "string" ? event.prompt : "";

    if (!prompt) {
      activeTurnPrompts.delete(key);
    } else {
      activeTurnPrompts.delete(key);
      activeTurnPrompts.set(key, prompt);
      trimOldestMap(activeTurnPrompts, 128);
    }

    if (isSubagentContext(ctx)) return undefined;

    const turn = resolveBeforeAgentStartTurn(ctx, prompt);
    const outcome = turn
      ? await runAutomaticContext({ ctx, ...turn, prompt, turnMessageDelivery: "before_agent_start" })
      : undefined;

    // Even when Host preparation failed or timed out, mark this turn attempted
    // so the immediate `context` hook does not pay a second full timeout stall.
    if (turn) markTurnPrepared(key, prompt, turn.turnId);

    const appendix = cachedSystemPromptAppendix(key);
    const nextSystemPrompt = appendix ? appendSystemPromptAppendix(event?.systemPrompt, appendix.text) : undefined;
    const turnMessage = outcome?.turnMessage;

    if (nextSystemPrompt === undefined && turnMessage === undefined) return undefined;

    return {
      ...(nextSystemPrompt !== undefined ? { systemPrompt: nextSystemPrompt } : {}),
      ...(turnMessage !== undefined ? { message: turnMessage } : {}),
    };
  });

  // Idempotent Channel 1 + idle-wake Channel 2 backstop for idle wakes
  // (chat-say, knock, restart, after-handoff), which bypass before_agent_start.
  pi.on("before_provider_request", (event, ctx) => {
    if (isSubagentContext(ctx)) return undefined;
    if (isCompactionSummarizerPayload(event?.payload) || isAdvisorPayload(event?.payload)) return undefined;

    let resolved: ReturnType<typeof roomBinding> = null;

    try {
      resolved = roomBinding(ctx);
    } catch {
      return undefined;
    }

    if (!resolved) return undefined;

    const { room, session } = resolved.binding;

    if (capturedAgentSession(session)?.isCompacting) return undefined;

    const key = activeTurnPromptKey(room, session);
    const appendix = cachedSystemPromptAppendix(key);
    let current = event?.payload;
    let changed = false;

    if (appendix?.text.trim()) {
      const withAppendix = ensureProviderPayloadAppendix(current, ctx?.model?.api, appendix.text);

      if (withAppendix !== undefined) {
        current = withAppendix;
        changed = true;
      }
    }

    const pendingTurn = sideRequest(ctx) ? undefined : pendingIdleTurnMessage(key);

    if (pendingTurn) {
      const withTurn = attachProviderPayloadTurnMessage(current, ctx?.model?.api, pendingTurn.text);

      if (withTurn !== undefined) {
        current = withTurn;
        changed = true;

        if (markIdleTurnMessageDelivered(key)) {
          recordInsulaPoint({
            room,
            operation: "injection.turn_message",
            outcomeClass: "ok",
            bytesIn: 0,
            bytesOut: pendingTurn.text.length,
          });
        }
      }
    }

    return changed ? current : undefined;
  });

  // Insula tool lifecycle. These two taps observe and nothing else: they read
  // no content, return nothing, and swallow their own failures, so no verdict
  // or result they sit beside can be changed by an observation.
  pi.on("tool_call", async (event, ctx) => {
    if (sideRequest(ctx) || ctx.agent?.id === "btw") return;

    try {
      const toolCallId = String(event?.toolCallId ?? "").trim();
      if (!toolCallId) return;
      const { room, session } = insulaSessionBinding(ctx);
      const key = insulaToolKey(room, session, toolCallId);
      if (insulaToolSpans.has(key)) return;
      const request = insulaRequestSpans.get(insulaRequestKey(room, session));
      const span = startInsulaSpan({
        room,
        operation: insulaToolOperation(event?.toolName),
        toolCallId,
        traceId: request?.traceId ?? null,
        parentSpanId: request?.spanId ?? null,
      });
      if (!span) return;
      insulaToolSpans.set(key, span);
      trimOldestMap(insulaToolSpans, 512);
    } catch {
      // Observation is never load-bearing.
    }
  });

  pi.on("tool_result", async (event, ctx) => {
    if (sideRequest(ctx) || ctx.agent?.id === "btw") return;

    try {
      const toolCallId = String(event?.toolCallId ?? "").trim();
      if (!toolCallId) return;
      const failed = Boolean(event?.isError);
      const { room, session } = insulaSessionBinding(ctx);
      const key = insulaToolKey(room, session, toolCallId);
      const span = insulaToolSpans.get(key);
      if (span) {
        insulaToolSpans.delete(key);
        endInsulaSpan(span, failed ? "error" : "ok", failed ? "tool_error" : null);
      }
      // A result point is distinct from the call span's end: every completed
      // call gets its own result fact, including the normal paired lifecycle.
      const request = insulaRequestSpans.get(insulaRequestKey(room, session));
      recordInsulaPoint({
        room,
        operation: "tool_result",
        toolCallId,
        traceId: span?.traceId ?? request?.traceId ?? null,
        parentSpanId: span?.spanId ?? request?.spanId ?? null,
        outcomeClass: failed ? "error" : "ok",
        errorClass: failed ? "tool_error" : null,
        scope: "tool_call",
      });
    } catch {
      // Observation is never load-bearing.
    }
  });

  // Chat draft. While the doorman's say is being answered, the assistant text
  // and the tools it uses are mirrored to the Host so the chat surface shows
  // the answer forming. Observation only: a failed report is warned about by
  // the doorman and changes nothing here.
  pi.on("message_start", (event) => {
    noteChatMessageStart(event?.message);
  });
  pi.on("message_update", (event) => {
    noteChatMessageUpdate(event?.message);
  });
  pi.on("message_end", (event) => {
    noteChatMessageEnd(event?.message);
  });
  pi.on("tool_execution_start", (event) => {
    noteChatToolStart(event);
  });
  pi.on("tool_execution_end", (event) => {
    noteChatToolEnd(event);
  });

  // Insula provider lifecycle. The main loop emits turn_start immediately
  // before its provider call. Advisor, side-stream, capture, and cache-refresh
  // traffic has no main turn event, so it never enters this correlation map.
  pi.on("turn_start", async (_event, ctx) => {
    try {
      const { room, session } = insulaSessionBinding(ctx);
      openInsulaRequest(room, session, "provider_replaced");
    } catch {
      // Observation is never load-bearing.
    }
  });

  pi.on("auto_retry_start", async (_event, ctx) => {
    try {
      const { room, session } = insulaSessionBinding(ctx);
      openInsulaRequest(room, session, "provider_retried");
    } catch {
      // Observation is never load-bearing.
    }
  });

  pi.on("turn_end", async (event, ctx) => {
    const response = messageText(event?.message);
    try {
      const settlement = insulaAssistantSettlement(event?.message);
      if (settlement) {
        const { room, session } = insulaSessionBinding(ctx);
        const key = insulaRequestKey(room, session);
        noteInsulaProviderRequestId(insulaRequestSpans.get(key), event?.message?.responseId);
        settleInsulaRequest(
          key,
          settlement.outcomeClass,
          settlement.errorClass,
          settlement,
        );
      }
    } catch {
      // Observation is never load-bearing.
    }
    // An empty assistant turn is exactly what the nonempty hard guard exists
    // to catch, so it must produce a receipt rather than a quiet return. The
    // old early exit left the contract pending and unsettled, which is the
    // one outcome the guard was supposed to make impossible.
    // `emitted` decides whether anything was said; the digest still covers the
    // response exactly as the provider returned it.
    const emitted = Boolean(response.trim());
    try {
      const resolved = roomBinding(ctx);

      if (!resolved) return;

      const { room, spirit, session } = resolved.binding;
      const key = activeTurnPromptKey(room, session);
      const stopReason = (event as { message?: { stopReason?: unknown } } | undefined)?.message?.stopReason;

      if (!isSubagentContext(ctx) && stopReason !== "error" && stopReason !== "aborted") {
        clearIdleTurnMessage(key, { commitHash: true });
      }

      const pending = pendingPresenceContracts.get(key);

      if (!pending) return;

      if (!emitted && !pending.nonemptyGuardId) {
        console.warn("[athanor] Presence refusal cites no guard: the contract carried no hard nonempty-response guard");
      }
      await settlePresence(
        { room, spirit, session },
        {
          contractId: pending.contractId,
          attempt: 1,
          evaluatedDirectives: pending.directiveIds,
          violations: emitted || !pending.nonemptyGuardId ? [] : [{
            directiveId: pending.nonemptyGuardId,
            reason: "The assistant turn emitted no text.",
          }],
          decision: emitted ? "accept" : "refuse",
          responseDigest: emitted ? responseDigest(response) : null,
        },
        `${pending.contractId}:settle:1`,
      );
      // Only a settled contract may be forgotten. Clearing before the Host
      // answers would lose the one receipt that says what happened.
      pendingPresenceContracts.delete(key);
    } catch (error) {
      console.warn(`[athanor] Presence settlement degraded: ${error instanceof Error ? error.message : String(error)}`);
    }
  });

  pi.on("agent_end", async (event, ctx) => {
    try {
      const { room, session } = insulaSessionBinding(ctx);
      const key = insulaRequestKey(room, session);
      const span = insulaRequestSpans.get(key);
      if (!span) return;
      const messages = Array.isArray(event?.messages) ? event.messages : [];
      const currentAssistant = [...messages].reverse().find((message) =>
        message?.role === "assistant"
        && typeof message?.timestamp === "number"
        && message.timestamp >= span.startedAtEpochMs
      );
      const fallback = insulaAssistantSettlement(currentAssistant);
      if (fallback) {
        noteInsulaProviderRequestId(span, currentAssistant?.responseId);
        settleInsulaRequest(key, fallback.outcomeClass, fallback.errorClass, fallback);
      } else settleInsulaRequest(key, "unknown", "provider_unsettled");
    } catch {
      // Observation is never load-bearing.
    }
  });


  // Task results never become automatic room memories: workers keep them in
  // their task book and the parent retains what it accepts. These taps only
  // feed the kitten_lineage_status diagnostics.
  const stopKittenProgress = pi.events?.on?.("task:subagent:progress", (payload: unknown) => {
    if (kittenLineageDisabled() || !payload || typeof payload !== "object") return;
    const joinKey = kittenLifecycleJoinKey(payload);
    noteKittenProgress(payload, joinKey);
    if (!joinKey) return;
    kittenProgressSeen.add(joinKey);
    trimOldestSet(kittenProgressSeen, 1_024);
  });

  const stopKittenLifecycle = pi.events?.on?.("task:subagent:lifecycle", (payload: unknown) => {
    if (kittenLineageDisabled() || !payload || typeof payload !== "object") return;
    const lifecycle = payload as Record<string, unknown>;
    const joinKey = kittenLifecycleJoinKey(lifecycle);
    noteKittenLifecycle(payload, String(lifecycle.id ?? "").trim(), kittenProgressSeen.has(joinKey));
    const status = String(lifecycle.status ?? "");
    if (status === "completed" || status === "failed" || status === "aborted") kittenProgressSeen.delete(joinKey);
  });

  pi.on("tool_call", async (event, ctx) => {
    if (!isMutateTool(event?.toolName)) return;
    try {
      const resolved = roomBinding(ctx);
      if (!resolved) return;
      markToolEvidence(resolved.binding, {
        paths: mutateToolPaths(event.toolName, event.input),
        cwd: String(ctx?.cwd ?? ""),
      });
    } catch {
      // An unreadable room costs the work hint, never the tool call.
    }
  });
  pi.on("tool_call", async (event, ctx) => {
    if (sideRequest(ctx) || ctx.agent?.id === "btw") return;

    try {
      const resolved = roomBinding(ctx);
      if (!resolved) return undefined;
      return await blockLessonRefusal(event, ctx, resolved.binding);
    } catch (error) {
      // tool_call errors fail closed, so a broken guard would refuse every write in the
      // session. The native TTSR interrupt still fires once; the operator sees this degrade.
      const reason = error instanceof Error ? error.message : String(error);
      console.warn(`[athanor] Block lesson guard degraded on ${event?.toolName}: ${reason}`);
      ctx?.ui?.notify?.(`The Athanor · Block lessons: guard degraded on ${event?.toolName} (${reason}). This call proceeds unguarded; review the change and check the Host if it repeats.`, "warning");
      return undefined;
    }
  });
  // OMP's matcher decided the fire; the ledger only learns it happened.
  pi.on("ttsr_triggered", async (event, ctx) => {
    if (!Array.isArray(event?.rules)) return;
    try {
      const resolved = roomBinding(ctx);
      if (!resolved) return;
      await recordNativeFires(resolved.binding, event.rules);
    } catch (error) {
      const reason = error instanceof Error ? error.message : String(error);
      console.warn(`[athanor] native lesson fire not recorded: ${reason}`);
    }
  });
  pi.on("message_start", async (event, ctx) => {
    if (event?.message?.customType !== "athanor-hallway-knock") return;
    const knockId = String(event?.message?.details?.knockId ?? "").trim();
    if (!knockId) return;
    const resolved = roomBinding(ctx);
    if (!resolved) return;
    await noteHallwayKnockTurnStart(resolved.binding, knockId);
  });

  // Never splices Athanor blocks into `messages`: per-call message re-splicing
  // stamps `markPerCallContextMessage` in OMP and breaks Anthropic caching.
  // Only handles worker lesson sync and idle wakes that bypassed before_agent_start.
  pi.on("context", async (event, ctx) => {
    if (sideRequest(ctx)) return;

    let resolvedRoom: ReturnType<typeof roomBinding> = null;

    try {
      resolvedRoom = roomBinding(ctx);
    } catch {
      return undefined;
    }

    if (!resolvedRoom) return undefined;

    const messages = Array.isArray(event?.messages) ? event.messages : [];
    const key = activeTurnPromptKey(resolvedRoom.binding.room, resolvedRoom.binding.session);
    const activePrompt = activeTurnPrompts.get(key);
    const origin = currentTurnOrigin(messages, activePrompt ?? null);
    const prompt = messageText(origin?.message);

    if (!origin || !prompt.trim()) return undefined;

    const turnKeys = turnKeysByMessage(messages);
    const turnId = turnKeys.get(origin.message);

    if (!turnId) return undefined;
    if (isSubagentContext(ctx) && !isWorkerSession(ctx)) return undefined;
    if (!isWorkerSession(ctx) && isTurnPrepared(key, prompt, turnId)) return undefined;

    await runAutomaticContext({ ctx, messages, origin, turnKeys, turnId, prompt, turnMessageDelivery: "provider_backstop" });

    return undefined;
  });


  pi.on("session_compact", async (event, ctx) => {
    let resolved: ReturnType<typeof roomBinding> = null;
    try {
      resolved = roomBinding(ctx);
    } catch (error) {
      ctx.ui?.notify?.(`The Athanor · Recall: policy did not invalidate after compaction (${error instanceof Error ? error.message : String(error)}). Run /spirit status to check home attachment.`, "warning");
      return;
    }

    if (!resolved) return;

    const { room, spirit, session: hostSession } = resolved.binding;
    const summary = event?.compactionEntry?.summary ?? event?.summary;
    const sessionKey = activeTurnPromptKey(room, hostSession);

    activeTurnPrompts.delete(sessionKey);
    invalidateSessionContext(sessionKey);
    try {
      await new RecallPolicyHostClient({
        room,
        spirit,
        session: hostSession,
      }).invalidateAfterCompaction(
        summary,
        `compaction:${String(event?.compactionEntry?.id || event?.id || Bun.hash(String(summary ?? "")))}`,
      );
    } catch (error) {
      if (error instanceof HostRefused) {
        const detail = `${error.failure.class}/${error.code}: ${error.message}`;
        console.warn(`[athanor] Recall Policy Host refused compaction invalidation (${detail})`);
        ctx.ui?.notify?.(`The Athanor · Recall: policy refused compaction invalidation (${detail}). Recent memories may stay muted; check the room state.`, "warning");
      } else {
        const detail = error instanceof Error ? error.message : String(error);
        console.warn(`[athanor] Recall Policy Host degraded during compaction: ${detail}`);
        ctx.ui?.notify?.(`The Athanor · Recall: policy did not invalidate after compaction (${detail}). Recent memories may stay muted; check that the Host is running.`, "warning");
      }
    }
  });

  pi.on("shutdown", async () => {
    // Close every still-open observation before the bounded writer flush, so a
    // request settles with its usage point and an unfinished tool becomes an
    // explicit cancellation instead of a dangling start.
    retireAllInsulaSpans();
    await closeInsulaWriter();
    stopKittenProgress?.();
    stopKittenLifecycle?.();
  });

  pi.on("agent_end", async (event, ctx) => {
    let resolved: ReturnType<typeof roomBinding> = null;
    try {
      resolved = roomBinding(ctx);
    } catch {
      resolved = null;
    }
    if (!resolved) return;
    const { room, spirit, operator, effectiveRoomDir } = resolved.context;
    const worker = isWorkerSession(ctx);
    const binding = resolved.binding;
    // The turn is over: its prompt must not be matched by the next one.
    const turnKey = activeTurnPromptKey(room, binding.session);

    if (!isSubagentContext(ctx)) {
      activeTurnPrompts.delete(turnKey);
      clearActivePreparedTurn(turnKey);
      clearIdleTurnMessage(turnKey, { commitHash: false });
    }
    try {
      await noteChatTurnEnd(binding, event);
    } catch (error) {
      // The doorman degrades on its own warning cadence; the turn still ends.
      console.warn(`[athanor] Chat doorman turn-end failed for ${room}: ${error instanceof Error ? error.message : String(error)}`);
    }
    // A worker's transcript is its own; it never enters the room's conversation
    // log, and it holds no Hallway Knock turn.
    if (worker) return;
    try {
      const capture = await logConversationWindow(
        binding,
        effectiveRoomDir,
        ctx,
        event?.messages || [],
        "agent_end",
        operator,
        spirit,
        process.env.ATHANOR_REPLAY_MODE !== "1",
      );
      const gigaWarning = settleGigaCapture(binding, ctx, capture.giga);

      if (gigaWarning) {
        ctx.ui?.notify?.(`The Athanor · ${gigaWarning}. Conversation continues; check giga_health if this persists.`, "warning");
      }
    } catch (error) {
      // Capture must never perturb the visible OMP turn, and the reason must
      // never vanish: the toast alone is undiagnosable.
      const reason = error instanceof Error ? error.message : String(error);
      console.warn(`[athanor] Conversation capture degraded for ${room}/${binding.session}: ${reason}`);
      ctx.ui?.notify?.(`The Athanor · Conversation capture: degraded for ${room} (${reason}). Conversation continues; check that the Host is running.`, "warning");
    } finally {
      await noteHallwayKnockTurnEnd(binding);
    }
  });

  installWorkerLifecycle(pi);
  installGuDelivery(pi, (ctx) => workerTaskOrigins(hostSessionIdentity(ctx)));
  registerSolarisaelTools(pi, release);
  // Replace history before adding any pending first-edit lessons.
  installOrihonTurns(pi, orihon, (ctx) => {
    const resolved = roomBinding(ctx);
    return resolved ? activeTurnPrompts.get(activeTurnPromptKey(resolved.binding.room, resolved.binding.session)) ?? null : null;
  });
  pi.on("context", (event, ctx) => {
    if (!detachAside || !heldBinding || isSubagentContext(ctx)) return;
    if (ctx.sessionManager?.getSessionId?.() !== heldBinding.session) return;

    const side = sideRequest(ctx);

    if (side && !side.conversationKey) return;

    const branch = ctx.sessionManager.getBranchView?.() ?? ctx.sessionManager.getBranch();

    return asideHistory(branch, event.messages, heldBinding, side?.conversationKey);
  });
  installParentLessons(pi);
}
