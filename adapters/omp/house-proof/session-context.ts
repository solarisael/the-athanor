// Session-level context delivery channels for the OMP adapter.
//
// Channel 1 (systemPrompt): freezes the Host's `system_prompt_appendix` by hash
// per session, appends it trailing after OMP's `<project-context>` in
// `before_agent_start`, and backs it up idempotently in `before_provider_request`
// for idle wakes and handoff (which bypass `before_agent_start`).
//
// Channel 2 (turn_message): emits one persisted `before_agent_start` custom
// message (`display: false`, `attribution: "agent"`) on native turns, or stages
// a single-shot payload attachment for `before_provider_request` on idle wakes
// (which bypass `before_agent_start`), only when the Host returns non-empty
// content whose hash differs from the last delivered hash.

import {
  DEFAULT_TURN_CONTEXT_TYPE,
  type PreparedContext,
  type SystemPromptAppendix,
  type TurnContextMessage,
} from "./context.ts";

const MAX_SESSIONS = 256;

export type TurnMessagePayload = {
  customType: string;
  content: string;
  display: false;
  attribution: "agent";
};

type ActivePreparedTurn = {
  prompt: string;
  turnId: string;
};

export type PendingIdleTurnMessage = {
  text: string;
  hash: string;
  delivered: boolean;
};

type SessionContextState = {
  appendix: SystemPromptAppendix | null;
  lastTurnHash: string | null;
  activeTurn: ActivePreparedTurn | null;
  pendingIdleTurnMessage: PendingIdleTurnMessage | null;
};

// enough: process-local map bounded to MAX_SESSIONS; move to session entries if
// an appendix cache must survive an in-turn adapter reload without one Host round-trip.
const sessionStates = new Map<string, SessionContextState>();

function trimOldest(): void {
  while (sessionStates.size > MAX_SESSIONS) {
    const oldest = sessionStates.keys().next();

    if (oldest.done) return;

    sessionStates.delete(oldest.value);
  }
}

function ensureState(sessionKey: string): SessionContextState {
  let state = sessionStates.get(sessionKey);

  if (!state) {
    state = { appendix: null, lastTurnHash: null, activeTurn: null, pendingIdleTurnMessage: null };
    sessionStates.set(sessionKey, state);
    trimOldest();
  }

  return state;
}

/**
 * Cache or refresh the session's frozen `system_prompt_appendix` by hash.
 * An omitted field (`undefined`) preserves the cached copy; an explicit `null`
 * clears it; a matching hash keeps the existing frozen text byte-identical.
 */
export function recordPreparedContext(
  sessionKey: string,
  prepared: Pick<PreparedContext, "system_prompt_appendix">,
): { appendix: SystemPromptAppendix | null; appendixChanged: boolean } {
  const state = ensureState(sessionKey);
  const incoming = prepared.system_prompt_appendix;

  if (incoming === undefined) return { appendix: state.appendix, appendixChanged: false };

  if (incoming === null) {
    const changed = state.appendix !== null;

    state.appendix = null;

    return { appendix: null, appendixChanged: changed };
  }

  if (state.appendix && state.appendix.hash === incoming.hash) {
    return { appendix: state.appendix, appendixChanged: false };
  }

  state.appendix = { text: incoming.text, hash: incoming.hash, mode: incoming.mode };

  return { appendix: state.appendix, appendixChanged: true };
}

/**
 * Emit a persisted `before_agent_start` message only when `turn_message` has
 * non-empty text and its hash differs from the last emitted turn hash.
 */
export function takeTurnMessage(
  sessionKey: string,
  turnMessage: TurnContextMessage | null | undefined,
): TurnMessagePayload | undefined {
  const state = ensureState(sessionKey);

  state.pendingIdleTurnMessage = null;

  if (!turnMessage || !turnMessage.text.trim()) return undefined;
  if (state.lastTurnHash === turnMessage.hash) return undefined;

  state.lastTurnHash = turnMessage.hash;

  return {
    customType: turnMessage.customType || DEFAULT_TURN_CONTEXT_TYPE,
    content: turnMessage.text,
    display: false,
    attribution: "agent",
  };
}

/**
 * Stash a single-shot `turn_message` prepared inside `pi.on("context")` on an
 * idle wake so `before_provider_request` attaches it to the outgoing turn
 * without splicing into OMP's `context` array.
 */
export function stageIdleTurnMessage(
  sessionKey: string,
  turnMessage: TurnContextMessage | null | undefined,
): boolean {
  const state = ensureState(sessionKey);

  state.pendingIdleTurnMessage = null;

  if (!turnMessage || !turnMessage.text.trim()) return false;
  if (state.lastTurnHash === turnMessage.hash) return false;

  state.pendingIdleTurnMessage = { text: turnMessage.text, hash: turnMessage.hash, delivered: false };

  return true;
}

export function pendingIdleTurnMessage(sessionKey: string): PendingIdleTurnMessage | null {
  return sessionStates.get(sessionKey)?.pendingIdleTurnMessage ?? null;
}

export function markIdleTurnMessageDelivered(sessionKey: string): boolean {
  const pending = sessionStates.get(sessionKey)?.pendingIdleTurnMessage;

  if (!pending || pending.delivered) return false;

  pending.delivered = true;

  return true;
}

/**
 * Clear the staged idle-wake `turn_message` once a turn settles cleanly.
 * Pass `{ commitHash: false }` on failed/aborted runs so `lastTurnHash` never
 * advances without a completed provider turn.
 */
export function clearIdleTurnMessage(
  sessionKey: string,
  options?: { commitHash?: boolean },
): void {
  const state = sessionStates.get(sessionKey);
  const pending = state?.pendingIdleTurnMessage;

  if (!state || !pending) return;

  const shouldCommit = options?.commitHash ?? true;

  if (shouldCommit && pending.delivered) state.lastTurnHash = pending.hash;
  state.pendingIdleTurnMessage = null;
}

export function cachedSystemPromptAppendix(sessionKey: string): SystemPromptAppendix | null {
  return sessionStates.get(sessionKey)?.appendix ?? null;
}

export function markTurnPrepared(sessionKey: string, prompt: string, turnId: string): void {
  ensureState(sessionKey).activeTurn = { prompt, turnId };
}

export function isTurnPrepared(sessionKey: string, prompt: string, turnId: string): boolean {
  const active = sessionStates.get(sessionKey)?.activeTurn;

  if (!active) return false;

  return active.turnId === turnId || (prompt.length > 0 && active.prompt === prompt);
}

export function clearActivePreparedTurn(sessionKey: string): void {
  const state = sessionStates.get(sessionKey);

  if (state) state.activeTurn = null;
}

/** Drop cached appendix and turn dedup state (compaction, session switch, shutdown). */
export function invalidateSessionContext(sessionKey: string): void {
  sessionStates.delete(sessionKey);
}

/** Test seam: clear every session's cached appendix and turn dedup state. */
export function resetSessionContextState(): void {
  sessionStates.clear();
}

export type ParsedDoorPrompt = {
  customType: string;
  field: string;
  id: string;
  turnId: string;
};

const APPENDIX_MARKER = "## Room identity\n- Room:";

function replaceOrAppendString(
  base: string,
  appendixText: string,
  marker: string | null = APPENDIX_MARKER,
): string | undefined {
  if (base.includes(appendixText)) return undefined;
  if (marker !== null) {
    const markerIndex = base.indexOf(marker);
    if (markerIndex !== -1) {
      const prefix = base.slice(0, markerIndex).trimEnd();
      return prefix.length > 0 ? `${prefix}\n\n${appendixText}` : appendixText;
    }
  }
  return base.length > 0 ? `${base}\n\n${appendixText}` : appendixText;
}

/**
 * Recognize a House door prompt (plain or legacy `<athanor-attention>`) when
 * OMP drains it through `before_agent_start`, so it never gains native-user
 * authority and keeps its door turn identity.
 */
export function parseDoorPrompt(prompt: string): ParsedDoorPrompt | null {
  const normalized = prompt.startsWith("<athanor-attention>\n")
    ? prompt.slice("<athanor-attention>\n".length)
    : prompt;

  const chatMatch = /^(?:\[Chat from [^\],]+, say ([^\]\s]+)\]|Chat surface message from [^\n]+ \(say ([^)\s]+)\)\.)/.exec(normalized);
  const chatId = chatMatch?.[1] ?? chatMatch?.[2];

  if (chatId) {
    return { customType: "athanor-chat-say", field: "sayId", id: chatId, turnId: `athanor-chat-say:${chatId}` };
  }

  const knockMatch = /^Hallway Knock[^\n]*\n[\s\S]*?(?:^|\n)- knock:\s*(\S+)/.exec(normalized);

  if (knockMatch?.[1]) {
    const id = knockMatch[1];

    return { customType: "athanor-hallway-knock", field: "knockId", id, turnId: `athanor-hallway-knock:${id}` };
  }

  const restartMatch = /^You restarted yourself \([^)]*(?:intent|restart) ([^)\s,]+)/.exec(normalized);

  if (restartMatch?.[1]) {
    const id = restartMatch[1];

    return { customType: "athanor-restart-continuation", field: "intentId", id, turnId: `athanor-restart-continuation:${id}` };
  }

  return null;
}

/**
 * Append or replace `appendixText` trailing after OMP's `<project-context>`
 * segment. Preserves OMP's `string[]` segment array (protecting Anthropic's
 * head cache breakpoint before `<project-context>`) and never duplicates an
 * earlier appendix version.
 */
export function appendSystemPromptAppendix(
  systemPrompt: string[] | string | undefined | null,
  appendixText: string,
): string[] | string | undefined {
  if (!appendixText.trim()) return undefined;

  if (Array.isArray(systemPrompt)) {
    if (systemPrompt.some((part) => typeof part === "string" && part.includes(appendixText))) {
      return undefined;
    }
    const existingIndex = systemPrompt.findIndex((part) => typeof part === "string" && part.includes(APPENDIX_MARKER));
    if (existingIndex !== -1) {
      const replaced = replaceOrAppendString(systemPrompt[existingIndex], appendixText);
      if (replaced === undefined) return undefined;
      const next = [...systemPrompt];
      next[existingIndex] = replaced;
      return next;
    }
    return [...systemPrompt, appendixText];
  }

  if (typeof systemPrompt === "string") {
    return replaceOrAppendString(systemPrompt, appendixText);
  }

  return [appendixText];
}

// ---------------------------------------------------------------------------
// Idempotent before_provider_request backstop (idle wakes, handoff)
// ---------------------------------------------------------------------------

function contentIncludes(content: unknown, needle: string): boolean {
  if (typeof content === "string") return content.includes(needle);
  if (!Array.isArray(content)) return false;

  return content.some((part: any) => typeof part?.text === "string" && part.text.includes(needle));
}

function patchAnthropicSystem(
  wire: Record<string, any>,
  api: string | undefined,
  appendixText: string,
  marker: string | null,
): Record<string, any> | undefined {
  if (Array.isArray(wire.system)) {
    if (wire.system.some((block: any) => typeof block?.text === "string" && block.text.includes(appendixText))) {
      return undefined;
    }
    const existingIndex = marker === null
      ? -1
      : wire.system.findIndex((block: any) => typeof block?.text === "string" && block.text.includes(marker));
    if (existingIndex !== -1) {
      const replaced = replaceOrAppendString(wire.system[existingIndex].text, appendixText, marker);
      if (replaced === undefined) return undefined;
      const nextSystem = [...wire.system];
      nextSystem[existingIndex] = { ...wire.system[existingIndex], text: replaced };
      return { ...wire, system: nextSystem };
    }
    return { ...wire, system: [...wire.system, { type: "text", text: appendixText }] };
  }

  if (typeof wire.system === "string") {
    const replaced = replaceOrAppendString(wire.system, appendixText, marker);
    return replaced === undefined ? undefined : { ...wire, system: replaced };
  }

  if (api === "anthropic-messages") {
    return { ...wire, system: [{ type: "text", text: appendixText }] };
  }

  return undefined;
}

function patchResponsesPayload(
  wire: Record<string, any>,
  api: string | undefined,
  appendixText: string,
  marker: string | null,
): Record<string, any> | undefined {
  // Chained Responses / Codex WebSocket frames extend a server-side response
  // that already holds the root system prefix; never mutate `instructions` or
  // re-insert developer items mid-chain.
  if (typeof wire.previous_response_id === "string" && wire.previous_response_id.length > 0) {
    return undefined;
  }

  if (typeof wire.instructions === "string") {
    if (wire.instructions.includes(appendixText)) return undefined;
    if (marker !== null && wire.instructions.includes(marker)) {
      const replaced = replaceOrAppendString(wire.instructions, appendixText, marker);
      return replaced === undefined ? undefined : { ...wire, instructions: replaced };
    }
  }

  const input = Array.isArray(wire.input) ? wire.input : null;
  let prefixEnd = 0;
  let lastDeveloper: Record<string, any> | null = null;
  let existingIndex = -1;

  if (input) {
    while (prefixEnd < input.length) {
      const item = input[prefixEnd];
      const isSystemRole = item?.role === "developer" || item?.role === "system";
      const isLeadingTools = item?.type === "additional_tools";

      if (!isSystemRole && !isLeadingTools) break;
      if (isSystemRole && contentIncludes(item.content, appendixText)) return undefined;
      if (marker !== null && isSystemRole && contentIncludes(item.content, marker)) existingIndex = prefixEnd;
      if (isSystemRole) lastDeveloper = item;
      prefixEnd += 1;
    }
  }

  if (input && existingIndex !== -1 && marker !== null) {
    const target = input[existingIndex];
    const nextItem = Array.isArray(target.content)
      ? {
          ...target,
          content: target.content.map((part: any) =>
            typeof part?.text === "string" && part.text.includes(marker)
              ? { ...part, text: replaceOrAppendString(part.text, appendixText, marker) ?? part.text }
              : part,
          ),
        }
      : { ...target, content: replaceOrAppendString(String(target.content ?? ""), appendixText, marker) ?? appendixText };
    const nextInput = [...input];
    nextInput[existingIndex] = nextItem;
    return { ...wire, input: nextInput };
  }

  if (input && lastDeveloper) {
    const appendedItem = Array.isArray(lastDeveloper.content)
      ? { type: "message", role: "developer", content: [{ type: "input_text", text: appendixText }] }
      : { role: "developer", content: appendixText };
    const nextInput = [...input.slice(0, prefixEnd), appendedItem, ...input.slice(prefixEnd)];

    return { ...wire, input: nextInput };
  }

  if (typeof wire.instructions === "string") {
    return { ...wire, instructions: wire.instructions.length > 0 ? `${wire.instructions}\n\n${appendixText}` : appendixText };
  }

  if (input && api === "openai-codex-responses") {
    const appendedItem = { type: "message", role: "developer", content: [{ type: "input_text", text: appendixText }] };
    const nextInput = [...input.slice(0, prefixEnd), appendedItem, ...input.slice(prefixEnd)];

    return { ...wire, input: nextInput };
  }

  if (api === "openai-responses" || api === "azure-openai-responses" || input) {
    return { ...wire, instructions: appendixText };
  }

  return undefined;
}

function patchGoogleInstructionField(
  instruction: unknown,
  appendixText: string,
  marker: string | null,
): { changed: boolean; value: unknown } {
  if (typeof instruction === "string") {
    const replaced = replaceOrAppendString(instruction, appendixText, marker);
    return replaced === undefined ? { changed: false, value: instruction } : { changed: true, value: replaced };
  }

  if (instruction && typeof instruction === "object" && Array.isArray((instruction as any).parts)) {
    const parts = (instruction as any).parts as any[];

    if (parts.some((part) => typeof part?.text === "string" && part.text.includes(appendixText))) {
      return { changed: false, value: instruction };
    }

    const existingIndex = marker === null
      ? -1
      : parts.findIndex((part) => typeof part?.text === "string" && part.text.includes(marker));
    if (existingIndex !== -1) {
      const replaced = replaceOrAppendString(parts[existingIndex].text, appendixText, marker);
      if (replaced === undefined) return { changed: false, value: instruction };
      const nextParts = [...parts];
      nextParts[existingIndex] = { ...parts[existingIndex], text: replaced };
      return { changed: true, value: { ...(instruction as Record<string, unknown>), parts: nextParts } };
    }

    return { changed: true, value: { ...(instruction as Record<string, unknown>), parts: [...parts, { text: appendixText }] } };
  }

  return { changed: true, value: { parts: [{ text: appendixText }] } };
}

function patchGooglePayload(
  wire: Record<string, any>,
  api: string | undefined,
  appendixText: string,
  marker: string | null,
): Record<string, any> | undefined {
  if (api === "google-interactions" || typeof wire.system_instruction === "string") {
    const existing = typeof wire.system_instruction === "string" ? wire.system_instruction : "";
    const replaced = replaceOrAppendString(existing, appendixText, marker);
    return replaced === undefined ? undefined : { ...wire, system_instruction: replaced };
  }

  if (wire.config && typeof wire.config === "object" && !Array.isArray(wire.config)) {
    // Gemini refuses systemInstruction alongside explicit cachedContent.
    if (wire.config.cachedContent !== undefined) return undefined;
    if (wire.config.systemInstruction === undefined && api !== "google-generative-ai" && api !== "google-vertex") {
      return undefined;
    }

    const patched = patchGoogleInstructionField(wire.config.systemInstruction, appendixText, marker);

    return patched.changed ? { ...wire, config: { ...wire.config, systemInstruction: patched.value } } : undefined;
  }

  if (wire.systemInstruction !== undefined) {
    const patched = patchGoogleInstructionField(wire.systemInstruction, appendixText, marker);

    return patched.changed ? { ...wire, systemInstruction: patched.value } : undefined;
  }

  if (api === "google-generative-ai" || api === "google-vertex") {
    return { ...wire, config: { systemInstruction: { parts: [{ text: appendixText }] } } };
  }

  return undefined;
}

function patchCompletionsMessages(
  wire: Record<string, any>,
  api: string | undefined,
  appendixText: string,
  marker: string | null,
): Record<string, any> | undefined {
  if (!Array.isArray(wire.messages)) return undefined;

  let prefixEnd = 0;
  let role: "system" | "developer" = "system";
  let existingIndex = -1;

  while (prefixEnd < wire.messages.length) {
    const message = wire.messages[prefixEnd];

    if (message?.role !== "system" && message?.role !== "developer") break;
    if (contentIncludes(message.content, appendixText)) return undefined;
    if (marker !== null && contentIncludes(message.content, marker)) existingIndex = prefixEnd;

    role = message.role;
    prefixEnd += 1;
  }

  if (existingIndex !== -1 && marker !== null) {
    const target = wire.messages[existingIndex];
    const nextMessage = Array.isArray(target.content)
      ? {
          ...target,
          content: target.content.map((part: any) =>
            typeof part?.text === "string" && part.text.includes(marker)
              ? { ...part, text: replaceOrAppendString(part.text, appendixText, marker) ?? part.text }
              : part,
          ),
        }
      : { ...target, content: replaceOrAppendString(String(target.content ?? ""), appendixText, marker) ?? appendixText };
    const nextMessages = [...wire.messages];
    nextMessages[existingIndex] = nextMessage;
    return { ...wire, messages: nextMessages };
  }

  if (prefixEnd === 0 && api !== "openai-completions") return undefined;

  const appended = { role, content: appendixText };

  return { ...wire, messages: [...wire.messages.slice(0, prefixEnd), appended, ...wire.messages.slice(prefixEnd)] };
}

function patchProviderPayloadSystem(
  payload: unknown,
  api: string | undefined,
  partText: string,
  marker: string | null,
): unknown | undefined {
  if (!partText.trim() || !payload || typeof payload !== "object" || Array.isArray(payload)) {
    return undefined;
  }

  const wire = payload as Record<string, any>;

  // Explicit model API wins over field-name heuristics (Google Interactions
  // carries `input[]` alongside `system_instruction`, like OpenAI Responses).
  if (api === "anthropic-messages") return patchAnthropicSystem(wire, api, partText, marker);
  if (api === "google-interactions" || api === "google-generative-ai" || api === "google-vertex") {
    return patchGooglePayload(wire, api, partText, marker);
  }
  if (api === "openai-codex-responses" || api === "openai-responses" || api === "azure-openai-responses") {
    return patchResponsesPayload(wire, api, partText, marker);
  }
  if (api === "openai-completions") return patchCompletionsMessages(wire, api, partText, marker);

  if (wire.system !== undefined) return patchAnthropicSystem(wire, api, partText, marker);
  if (
    wire.system_instruction !== undefined
    || wire.systemInstruction !== undefined
    || (wire.config && typeof wire.config === "object" && wire.config.systemInstruction !== undefined)
  ) {
    return patchGooglePayload(wire, api, partText, marker);
  }
  if (wire.instructions !== undefined || Array.isArray(wire.input)) {
    return patchResponsesPayload(wire, api, partText, marker);
  }
  if (Array.isArray(wire.messages)) return patchCompletionsMessages(wire, api, partText, marker);

  return undefined;
}

/**
 * Ensure `appendixText` appears once in the provider wire payload's system
 * channel. Replaces any older Room identity appendix in place and returns
 * `undefined` when already present (strictly idempotent).
 */
export function ensureProviderPayloadAppendix(
  payload: unknown,
  api: string | undefined,
  appendixText: string,
): unknown | undefined {
  return patchProviderPayloadSystem(payload, api, appendixText, APPENDIX_MARKER);
}

/**
 * Append a distinct system-prompt part (such as Orihon live instructions on an
 * idle wake) to the provider wire payload's system channel without overwriting
 * existing sections. Strictly idempotent.
 */
export function ensureProviderPayloadSystemPart(
  payload: unknown,
  api: string | undefined,
  partText: string,
): unknown | undefined {
  return patchProviderPayloadSystem(payload, api, partText, null);
}

// ---------------------------------------------------------------------------
// Compaction summarizer guard & idle-wake Channel 2 payload attachment
// ---------------------------------------------------------------------------

// OMP's `#compactWithFallbackModel` (`session-maintenance.ts`) routes summary
// calls through `before_provider_request` with `SUMMARIZATION_SYSTEM_PROMPT` in
// the system channel before `session_compact` fires.
const COMPACTION_SUMMARIZER_MARKERS = [
  "Summarize user–AI coding-assistant conversations in the exact specified structured format.",
  "follow only this system prompt and the harness-provided summarization request.",
] as const;

const ADVISOR_SYSTEM_MARKERS = [
  "User, code-quality, robustness advocate; peer-shadow main agent.",
  "Surface commentary via `advise`:",
] as const;

function hasSystemMarkers(value: unknown, markers: readonly string[]): boolean {
  if (typeof value === "string") {
    return markers.some((marker) => value.includes(marker));
  }
  if (Array.isArray(value)) {
    return value.some((part: any) => hasSystemMarkers(part?.text ?? part?.content, markers));
  }
  if (value && typeof value === "object") {
    const record = value as Record<string, unknown>;

    return hasSystemMarkers(record.parts ?? record.text ?? record.content, markers);
  }

  return false;
}

function leadingSystemHasMarkers(items: unknown, markers: readonly string[]): boolean {
  if (!Array.isArray(items)) return false;

  for (const item of items) {
    const role = (item as any)?.role;
    const isLeadingTools = (item as any)?.type === "additional_tools";

    if (role !== "system" && role !== "developer" && !isLeadingTools) break;
    if ((role === "system" || role === "developer") && hasSystemMarkers((item as any)?.content, markers)) {
      return true;
    }
  }

  return false;
}

function payloadSystemHasMarkers(wire: Record<string, any>, markers: readonly string[]): boolean {
  if (hasSystemMarkers(wire.systemPrompt, markers)) return true;
  if (hasSystemMarkers(wire.system, markers)) return true;
  if (hasSystemMarkers(wire.instructions, markers)) return true;
  if (hasSystemMarkers(wire.system_instruction, markers)) return true;
  if (hasSystemMarkers(wire.systemInstruction, markers)) return true;
  if (hasSystemMarkers(wire.config?.systemInstruction, markers)) return true;
  if (leadingSystemHasMarkers(wire.messages, markers)) return true;
  if (leadingSystemHasMarkers(wire.input, markers)) return true;

  return false;
}

function toolsContainAdvise(tools: unknown): boolean {
  if (!Array.isArray(tools)) return false;

  return tools.some((tool: any) => {
    if (!tool || typeof tool !== "object") return false;
    if (tool.name === "advise" || tool.function?.name === "advise") return true;

    return Array.isArray(tool.functionDeclarations)
      && tool.functionDeclarations.some((decl: any) => decl?.name === "advise");
  });
}

/**
 * True when `payload` is an OMP fallback compaction summarizer request.
 * Checks only system-prompt channels so user text quoting summarization
 * prompts on a real room turn never triggers a false positive.
 */
export function isCompactionSummarizerPayload(payload: unknown): boolean {
  if (!payload || typeof payload !== "object" || Array.isArray(payload)) return false;

  return payloadSystemHasMarkers(payload as Record<string, any>, COMPACTION_SUMMARIZER_MARKERS);
}

/**
 * True when `payload` is an OMP advisor-agent request.
 * OMP runs advisors through the primary host `onPayload` callback with
 * `TOP_LEVEL_AGENT` context, so payload inspection catches them reliably.
 */
export function isAdvisorPayload(payload: unknown): boolean {
  if (!payload || typeof payload !== "object" || Array.isArray(payload)) return false;

  const wire = payload as Record<string, any>;

  if (toolsContainAdvise(wire.tools) || toolsContainAdvise(wire.config?.tools)) return true;

  return payloadSystemHasMarkers(wire, ADVISOR_SYSTEM_MARKERS);
}

function appendContentText(
  content: unknown,
  turnText: string,
  textBlockType: "text" | "input_text",
): unknown | undefined {
  if (contentIncludes(content, turnText)) return undefined;

  if (typeof content === "string") {
    return content.length > 0 ? `${content}\n\n${turnText}` : turnText;
  }

  if (Array.isArray(content)) {
    return [...content, { type: textBlockType, text: turnText }];
  }

  return undefined;
}

function isAnthropicToolResultMessage(message: unknown): boolean {
  const content = (message as { content?: unknown } | null | undefined)?.content;

  return Array.isArray(content)
    && content.some((block: any) => block && typeof block === "object" && block.type === "tool_result");
}

function patchTrailingMessagesTurn(
  wire: Record<string, any>,
  turnText: string,
): Record<string, any> | undefined {
  if (!Array.isArray(wire.messages) || wire.messages.length === 0) return undefined;

  let targetIndex = -1;

  for (let index = wire.messages.length - 1; index >= 0; index -= 1) {
    const message = wire.messages[index];
    const role = message?.role;

    if (role === "assistant") break;
    if (role === "user") {
      if (isAnthropicToolResultMessage(message)) break;

      targetIndex = index;
      break;
    }
  }

  if (targetIndex < 0) return undefined;

  const target = wire.messages[targetIndex];
  const nextContent = appendContentText(target.content, turnText, "text");

  if (nextContent === undefined) return undefined;

  const nextMessages = [...wire.messages];

  nextMessages[targetIndex] = { ...target, content: nextContent };

  return { ...wire, messages: nextMessages };
}

function patchTrailingResponsesTurn(
  wire: Record<string, any>,
  turnText: string,
): Record<string, any> | undefined {
  if (!Array.isArray(wire.input) || wire.input.length === 0) return undefined;

  let targetIndex = -1;

  for (let index = wire.input.length - 1; index >= 0; index -= 1) {
    const item = wire.input[index];

    if (item?.role === "assistant" || item?.type === "function_call" || item?.type === "custom_tool_call") break;
    if (item?.role === "user") {
      targetIndex = index;
      break;
    }
  }

  if (targetIndex < 0) return undefined;

  const target = wire.input[targetIndex];
  const nextContent = appendContentText(target.content, turnText, "input_text");

  if (nextContent === undefined) return undefined;

  const nextInput = [...wire.input];

  nextInput[targetIndex] = { ...target, content: nextContent };

  return { ...wire, input: nextInput };
}

function patchTrailingGoogleInteractionsTurn(
  wire: Record<string, any>,
  turnText: string,
): Record<string, any> | undefined {
  if (!Array.isArray(wire.input) || wire.input.length === 0) return undefined;

  let targetIndex = -1;

  for (let index = wire.input.length - 1; index >= 0; index -= 1) {
    const step = wire.input[index];

    if (step?.type === "model_output" || step?.type === "thought" || step?.type === "function_call") break;
    if (step?.type === "user_input") {
      targetIndex = index;
      break;
    }
  }

  if (targetIndex < 0) return undefined;

  const target = wire.input[targetIndex];
  const nextContent = appendContentText(target.content, turnText, "text");

  if (nextContent === undefined) return undefined;

  const nextInput = [...wire.input];

  nextInput[targetIndex] = { ...target, content: nextContent };

  return { ...wire, input: nextInput };
}

function patchTrailingGoogleContentsTurn(
  wire: Record<string, any>,
  turnText: string,
): Record<string, any> | undefined {
  if (!Array.isArray(wire.contents) || wire.contents.length === 0) return undefined;

  let targetIndex = -1;

  for (let index = wire.contents.length - 1; index >= 0; index -= 1) {
    const entry = wire.contents[index];

    if (entry?.role === "model") break;
    if (
      entry?.role === "user"
      && Array.isArray(entry.parts)
      && !entry.parts.some((part: any) => part?.functionResponse !== undefined)
    ) {
      targetIndex = index;
      break;
    }
  }

  if (targetIndex < 0) return undefined;

  const target = wire.contents[targetIndex];

  if (contentIncludes(target.parts, turnText)) return undefined;

  const nextContents = [...wire.contents];

  nextContents[targetIndex] = { ...target, parts: [...target.parts, { text: turnText }] };

  return { ...wire, contents: nextContents };
}

/**
 * Attach an idle-wake `turn_message` to the current turn's trailing user
 * message in the outgoing provider payload without splicing OMP's `context`
 * array. Strictly idempotent; returns `undefined` when already present or when
 * no trailing user message exists for the active turn.
 */
export function attachProviderPayloadTurnMessage(
  payload: unknown,
  api: string | undefined,
  turnText: string,
): unknown | undefined {
  if (!turnText.trim() || !payload || typeof payload !== "object" || Array.isArray(payload)) {
    return undefined;
  }

  const wire = payload as Record<string, any>;

  if (api === "anthropic-messages" || api === "openai-completions") {
    return patchTrailingMessagesTurn(wire, turnText);
  }
  if (api === "google-interactions") {
    return patchTrailingGoogleInteractionsTurn(wire, turnText);
  }
  if (api === "google-generative-ai" || api === "google-vertex") {
    return patchTrailingGoogleContentsTurn(wire, turnText);
  }
  if (api === "openai-codex-responses" || api === "openai-responses" || api === "azure-openai-responses") {
    return patchTrailingResponsesTurn(wire, turnText);
  }

  if (Array.isArray(wire.contents)) return patchTrailingGoogleContentsTurn(wire, turnText);
  if (Array.isArray(wire.input)) {
    const isInteractions = wire.input.some((step: any) => step?.type === "user_input");

    return isInteractions
      ? patchTrailingGoogleInteractionsTurn(wire, turnText)
      : patchTrailingResponsesTurn(wire, turnText);
  }
  if (Array.isArray(wire.messages)) return patchTrailingMessagesTurn(wire, turnText);

  return undefined;
}

