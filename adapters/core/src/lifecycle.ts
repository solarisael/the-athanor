// Level 2 lifecycle for a harness that is not OMP: the House context going
// into a turn, and the conversation window coming out of it.
import { AUTOMATIC_CONTEXT_IO_TIMEOUT_MS, CAPTURE_TIMEOUT_MS } from "../../omp/house-proof/constants.ts";
import {
  planContextLessons,
  prepareContext,
  type ContextPrepareRequest,
  type PreparedContext,
} from "../../omp/house-proof/context.ts";
import type { ConversationCapture } from "../../omp/house-proof/conversation-log.ts";
import { hostCommand, HostUnavailable, sendHostCommand, type HostBinding } from "../../omp/house-proof/host.ts";
import type { RoomContext } from "../../omp/house-proof/room.ts";

const CONVERSATION_LOG = "athanor.shell.conversation_log";
const SHELL_RESULT = "athanor.shell.result";

export type PresenceContextOptions = { includeAppendix?: boolean; includeTurnMessage?: boolean };

export type TurnContextRequest = Pick<
  ContextPrepareRequest,
  | "turnId"
  | "prompt"
  | "nativeUser"
  | "visibleTurnIds"
  | "history"
  | "contextCharacters"
  | "userTurnOrdinal"
  | "freshConversation"
  | "toolEvidenceEpoch"
  | "deliverTurnMessage"
> & { automaticRecall: boolean };

export type VisibleTurnMessage = { role: "user" | "assistant"; id?: string; text: string; timestamp?: string };

export type ConversationWindow = {
  roomDir: string;
  operator: string;
  spirit: string;
  source: string;
  // False observes the window without making it durable.
  persist: boolean;
  messages: VisibleTurnMessage[];
};

export function hostBinding(room: RoomContext, session: string): HostBinding {
  return { room: room.room, spirit: room.spirit, session };
}

/**
 * The prepared context as one text to inject. The appendix belongs once per
 * conversation; the turn message belongs to each turn, and at session start
 * it carries what the Host already consumed for this session, such as the
 * Hallway bell. Each part is trimmed; empty parts drop out.
 */
export function formatPresenceContext(
  response: Pick<PreparedContext, "system_prompt_appendix" | "turn_message">,
  options: PresenceContextOptions = {},
): string {
  const { includeAppendix = false, includeTurnMessage = true } = options;
  const parts = [
    includeAppendix ? response.system_prompt_appendix?.text : undefined,
    includeTurnMessage ? response.turn_message?.text : undefined,
  ];

  return parts.map((part) => part?.trim() ?? "").filter(Boolean).join("\n\n");
}

/**
 * Plans the turn's lessons and prepares its context within one
 * AUTOMATIC_CONTEXT_IO_TIMEOUT_MS budget, the deadline the Host also holds.
 * The session is always the room's top-level conversation.
 */
export async function requestTurnContext(
  binding: HostBinding,
  request: TurnContextRequest,
  signal?: AbortSignal,
): Promise<PreparedContext> {
  const { automaticRecall, ...turn } = request;
  const capabilities = { automaticRecall, topLevel: true };
  const deadline = Date.now() + AUTOMATIC_CONTEXT_IO_TIMEOUT_MS;
  const budget = AbortSignal.timeout(AUTOMATIC_CONTEXT_IO_TIMEOUT_MS);
  const bounded = signal ? AbortSignal.any([signal, budget]) : budget;

  try {
    const plan = await planContextLessons(binding, {
      turnId: turn.turnId,
      activeProject: null,
      managerAvailable: false,
      deadline,
      nativeUser: turn.nativeUser,
      capabilities,
    }, bounded);

    return await prepareContext(binding, {
      ...turn,
      existingBlockKinds: [],
      activeProject: null,
      toolEvidenceRevision: 0,
      capabilities,
      planToken: plan.token,
      legacyMemo: null,
      priorPresence: null,
    }, bounded);
  } catch (error) {
    if (!budget.aborted || signal?.aborted) throw error;

    const timeout = new HostUnavailable(`automatic context timed out after ${AUTOMATIC_CONTEXT_IO_TIMEOUT_MS} ms`);

    timeout.code = "request_timeout";
    throw timeout;
  }
}

/**
 * Hands the visible window to the Host, which owns turn identity, dedupe, and
 * durability (crates/hearth/src/conversation.rs). Waits CAPTURE_TIMEOUT_MS.
 */
export async function recordConversationTurn(
  binding: HostBinding,
  window: ConversationWindow,
  signal?: AbortSignal,
): Promise<ConversationCapture> {
  const command = hostCommand(binding, CONVERSATION_LOG, "shell", {
    conversation_request: {
      roomDir: window.roomDir,
      sessionId: binding.session,
      operator: window.operator,
      spirit: window.spirit,
      source: window.source,
      persist: window.persist,
      // The Host refuses unknown message fields.
      messages: window.messages.map(({ role, id, text, timestamp }) => ({ role, id, text, timestamp })),
      // gigaCaptureRequest (adapters/omp/giga.ts) reads the same switches but
      // derives `subagent` from an OMP session file. This window is always the
      // room's top-level conversation.
      giga: {
        gigaEnabled: process.env.ATHANOR_GIGA_ENABLED === "1",
        hippocampusEnabled: process.env.ATHANOR_HIPPOCAMPUS_ENABLED === "1",
        replayMode: process.env.ATHANOR_REPLAY_MODE === "1",
        subagent: false,
        projectKeys: process.env.ATHANOR_GIGA_PROJECT_KEY ? [process.env.ATHANOR_GIGA_PROJECT_KEY] : [],
      },
    },
  });
  const response = await sendHostCommand(command, new Set([SHELL_RESULT]), signal, CAPTURE_TIMEOUT_MS);
  const result = response.result as Record<string, unknown> | undefined;

  if (!result || typeof result !== "object") throw new Error("Athanor Host conversation response omitted result");
  if (result.ok === false) {
    const errors = Array.isArray(result.errors) ? result.errors.join("; ") : "";

    throw new Error(errors || "Athanor Host refused conversation capture");
  }

  return result as unknown as ConversationCapture;
}
