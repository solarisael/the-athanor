// Antigravity lifecycle hooks for one provisioned room: SessionStart and
// PreInvocation inject House context, Stop captures the conversation.
//
// Antigravity runs this file once per hook, with the event as JSON on stdin,
// and parses stdout strictly with protojson
// (~/.gemini/antigravity-cli/builtin/skills/agy-customizations/docs/hooks.md).
// Only `injectSteps` and `decision` leave here: any other key, such as
// `additionalContext`, voids the whole output. Every failure fails open.
import path from "node:path";
import {
  errorText,
  formatPresenceContext,
  hostBinding,
  readJsonState,
  recordConversationTurn,
  requestTurnContext,
  resolveHostEnvironment,
  resolveRoom,
  writeJsonStateAtomic,
  type HostBinding,
  type PreparedContext,
} from "../../core/src/index.ts";
import {
  currentUserTurn,
  lastAnsweredTurnId,
  readAntigravityTranscript,
  type TranscriptMessage,
} from "./transcript.ts";

// SessionStart prepares no user prompt, so its turn is named here.
const SESSION_START_TURN = "agy-session-start";
const TOOL_EVIDENCE_EPOCH = "antigravity-hook-v1";
const ALLOW = { decision: "allow" } as const;

export type AntigravityHookInput = {
  hookEventName?: string;
  conversationId?: string;
  rootConversationId?: string;
  cwd?: string;
  workspacePaths?: string[];
  transcriptPath?: string;
  artifactDirectoryPath?: string;
  lastUserInput?: string;
  // The model call's index within the turn: 0 opens the turn, and each
  // follow-up after tool results counts up.
  invocationNum?: number;
};

export type AntigravityHookOutput = {
  injectSteps?: Array<{ systemMessage: { systemMessage: string } }>;
  decision?: "allow";
};

export type ConversationState = {
  conversationId: string;
  binding: HostBinding;
  operator: string;
  roomDir: string;
  // The user turn PreInvocation prepared last.
  lastTurnId: string | null;
  // The answered user turn Stop captured last.
  lastCapturedTurnId: string | null;
  // The appendix this conversation received; null until one is injected.
  appendixHash: string | null;
};

export type HookDependencies = {
  env: NodeJS.ProcessEnv;
  log(message: string): void;
  // Sets the Host keys house-proof/host.ts reads from process.env, or refuses.
  resolveHost(): void;
  requestTurnContext: typeof requestTurnContext;
  recordConversationTurn: typeof recordConversationTurn;
};

export const liveDependencies: HookDependencies = {
  env: process.env,
  log: (message) => process.stderr.write(`[athanor-antigravity] ${message}\n`),
  resolveHost: () => {
    resolveHostEnvironment();
  },
  requestTurnContext,
  recordConversationTurn,
};

type Conversation = { id: string; session: string; statePath: string };

function text(value: unknown): string {
  return typeof value === "string" ? value.trim() : "";
}

// Null for a subagent: its conversation id differs from its root's, and the
// House prepares and captures only the room's own conversation.
function conversationOf(input: AntigravityHookInput): Conversation | null {
  const id = text(input.conversationId);
  const root = text(input.rootConversationId);
  const artifacts = text(input.artifactDirectoryPath);

  if (!id || !artifacts) throw new Error("the hook input has no conversationId or artifactDirectoryPath");
  if (root && root !== id) return null;

  // Antigravity's hook guide keeps hook state under the conversation's
  // artifact scratch folder; it lives and dies with the conversation.
  return { id, session: `agy-${id}`, statePath: path.join(artifacts, "scratch", ".athanor-hook-state.json") };
}

function readState(conversation: Conversation, log: HookDependencies["log"]): ConversationState | undefined {
  try {
    return readJsonState<ConversationState>(conversation.statePath);
  } catch (error) {
    log(`hook state reset: ${errorText(error)}`);

    return undefined;
  }
}

// The room comes from the agent's working directory, or from
// ATHANOR_CLIENT_ROOM_DIR when the keeper projects one.
function openConversation(conversation: Conversation, input: AntigravityHookInput, saved: ConversationState | undefined): ConversationState {
  const launchDir = text(input.cwd) || text(input.workspacePaths?.[0]);

  if (!launchDir) throw new Error("the hook input names no working directory");

  const room = resolveRoom(conversation.session, launchDir);

  return {
    lastTurnId: null,
    lastCapturedTurnId: null,
    appendixHash: null,
    ...saved,
    conversationId: conversation.id,
    binding: hostBinding(room, conversation.session),
    operator: room.operator,
    roomDir: room.effectiveRoomDir,
  };
}

function readTranscript(input: AntigravityHookInput, conversation: Conversation): TranscriptMessage[] {
  const transcript = text(input.transcriptPath);

  return transcript ? readAntigravityTranscript(transcript, conversation.id) : [];
}

// The visible window as prepareContext reads it. A turn the transcript has
// not logged yet joins the window with its prompt.
function contextWindow(messages: TranscriptMessage[], turnId: string, prompt: string) {
  const history = messages.map((message) => ({ kind: message.role, text: message.text, turnId: message.id }));
  const visibleTurnIds = messages.map((message) => message.id);

  if (!visibleTurnIds.includes(turnId)) {
    visibleTurnIds.push(turnId);

    if (prompt) history.push({ kind: "user", text: prompt, turnId });
  }

  return {
    history,
    visibleTurnIds,
    contextCharacters: history.reduce((sum, turn) => sum + turn.text.length, 0),
    userTurnOrdinal: history.filter((turn) => turn.kind === "user").length,
  };
}

// One persisted system message per hook. The appendix enters a conversation
// once; repeating it would break the provider's prompt cache.
function inject(
  conversation: Conversation,
  state: ConversationState,
  prepared: PreparedContext,
  includeAppendix: boolean,
): AntigravityHookOutput {
  const context = formatPresenceContext(prepared, { includeAppendix });
  const appendix = prepared.system_prompt_appendix;

  if (includeAppendix && appendix?.text.trim()) state.appendixHash = appendix.hash;

  writeJsonStateAtomic(conversation.statePath, state);

  return context ? { injectSteps: [{ systemMessage: { systemMessage: context } }] } : {};
}

// Opening the session consumes the Hallway bell for it, so the turn message
// rides along with the appendix or the bell never reaches turn 1.
async function sessionStart(input: AntigravityHookInput, conversation: Conversation, deps: HookDependencies) {
  deps.resolveHost();

  const state = openConversation(conversation, input, readState(conversation, deps.log));

  // The binding outlives a Host failure below, so PreInvocation can recover.
  writeJsonStateAtomic(conversation.statePath, state);

  const messages = readTranscript(input, conversation);
  const prepared = await deps.requestTurnContext(state.binding, {
    turnId: SESSION_START_TURN,
    prompt: "",
    nativeUser: false,
    automaticRecall: false,
    freshConversation: true,
    deliverTurnMessage: true,
    toolEvidenceEpoch: TOOL_EVIDENCE_EPOCH,
    ...contextWindow(messages, SESSION_START_TURN, ""),
  });

  return inject(conversation, state, prepared, state.appendixHash === null);
}

// PreInvocation runs before every model call. Only the call that opens a new
// user turn reaches the Host.
async function preInvocation(input: AntigravityHookInput, conversation: Conversation, deps: HookDependencies) {
  if ((input.invocationNum ?? 0) > 0) return {};

  const messages = readTranscript(input, conversation);
  const turn = currentUserTurn(messages, conversation.id, input.lastUserInput);

  if (!turn) return {};

  const saved = readState(conversation, deps.log);

  if (turn.turnId === saved?.lastTurnId) return {};

  deps.resolveHost();

  const state = saved ?? openConversation(conversation, input, undefined);
  // No appendix yet: SessionStart never reached the Host, so this turn opens
  // the conversation and carries the appendix.
  const opening = state.appendixHash === null;
  const prepared = await deps.requestTurnContext(state.binding, {
    turnId: turn.turnId,
    prompt: turn.prompt,
    nativeUser: true,
    automaticRecall: deps.env.ATHANOR_DISABLE_AUTO_RECALL !== "1",
    freshConversation: opening,
    deliverTurnMessage: true,
    toolEvidenceEpoch: TOOL_EVIDENCE_EPOCH,
    ...contextWindow(messages, turn.turnId, turn.prompt),
  });

  state.lastTurnId = turn.turnId;

  // Mode-invariant appendix: re-inject only if opening or if the appendix hash
  // genuinely changed (e.g. pulse edit or recovered paper boat).
  const nextAppendixHash = prepared.system_prompt_appendix?.hash?.trim() ?? "";
  const appendixChanged = Boolean(nextAppendixHash) && nextAppendixHash !== state.appendixHash;

  return inject(conversation, state, prepared, opening || appendixChanged);
}

// The Host dedupes turns itself; the captured turn id spares it a resend when
// Stop fires again without a new answer.
async function stop(input: AntigravityHookInput, conversation: Conversation, deps: HookDependencies) {
  const messages = readTranscript(input, conversation);
  const turnId = lastAnsweredTurnId(messages);

  if (!turnId) return ALLOW;

  const saved = readState(conversation, deps.log);

  if (turnId === saved?.lastCapturedTurnId) return ALLOW;

  deps.resolveHost();

  const state = saved ?? openConversation(conversation, input, undefined);

  await deps.recordConversationTurn(state.binding, {
    roomDir: state.roomDir,
    operator: state.operator,
    spirit: state.binding.spirit,
    source: "antigravity_stop",
    persist: deps.env.ATHANOR_ANTIGRAVITY_PERSIST !== "0" && deps.env.ATHANOR_REPLAY_MODE !== "1",
    messages,
  });

  state.lastCapturedTurnId = turnId;
  writeJsonStateAtomic(conversation.statePath, state);

  return ALLOW;
}

export async function handleHookEvent(
  input: AntigravityHookInput,
  deps: HookDependencies = liveDependencies,
): Promise<AntigravityHookOutput> {
  const event = text(input.hookEventName);
  const failOpen: AntigravityHookOutput = event === "Stop" ? ALLOW : {};

  try {
    const conversation = conversationOf(input);

    if (!conversation) return failOpen;

    switch (event) {
      case "SessionStart":
        return await sessionStart(input, conversation, deps);
      case "PreInvocation":
        return await preInvocation(input, conversation, deps);
      case "Stop":
        return await stop(input, conversation, deps);
      default:
        return failOpen;
    }
  } catch (error) {
    deps.log(`${event || "unnamed hook"} degraded: ${errorText(error)}`);

    return failOpen;
  }
}

if (import.meta.main) {
  let output: AntigravityHookOutput = {};

  try {
    output = await handleHookEvent(JSON.parse(await Bun.stdin.text()));
  } catch (error) {
    liveDependencies.log(`unreadable hook input: ${errorText(error)}`);
  }

  process.stdout.write(`${JSON.stringify(output)}\n`);
}
