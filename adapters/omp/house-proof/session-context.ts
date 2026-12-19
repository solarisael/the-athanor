// Session-level context delivery channels for the OMP adapter.
//
// Channel 1 (systemPrompt): freezes the Host's `system_prompt_appendix` by hash
// per session, appends it trailing after OMP's `<project-context>` in
// `before_agent_start`, and backs it up idempotently in `before_provider_request`
// for idle wakes and handoff (which bypass `before_agent_start`).
//
// Channel 2 (turn_message): emits one persisted `before_agent_start` custom
// message (`display: false`, `attribution: "agent"`) only when the Host returns
// non-empty content whose hash differs from the last emitted hash.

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

type SessionContextState = {
  appendix: SystemPromptAppendix | null;
  lastTurnHash: string | null;
  activeTurn: ActivePreparedTurn | null;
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
    state = { appendix: null, lastTurnHash: null, activeTurn: null };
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
  if (!turnMessage || !turnMessage.text.trim()) return undefined;

  const state = ensureState(sessionKey);

  if (state.lastTurnHash === turnMessage.hash) return undefined;

  state.lastTurnHash = turnMessage.hash;

  return {
    customType: turnMessage.customType || DEFAULT_TURN_CONTEXT_TYPE,
    content: turnMessage.text,
    display: false,
    attribution: "agent",
  };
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

/**
 * Recognize a House door prompt (`<athanor-attention>`) when OMP drains it
 * through `before_agent_start`, so it never gains native-user authority and
 * keeps its door turn identity.
 */
export function parseDoorPrompt(prompt: string): ParsedDoorPrompt | null {
  if (!prompt.startsWith("<athanor-attention>\n")) return null;

  const chatMatch = /(?:^|\n)Chat surface message from [^\n]+ \(say ([^)\s]+)\)\./.exec(prompt);

  if (chatMatch?.[1]) {
    const id = chatMatch[1];

    return { customType: "athanor-chat-say", field: "sayId", id, turnId: `athanor-chat-say:${id}` };
  }

  const knockMatch = /(?:^|\n)- knock:\s*(\S+)/.exec(prompt);

  if (knockMatch?.[1]) {
    const id = knockMatch[1];

    return { customType: "athanor-hallway-knock", field: "knockId", id, turnId: `athanor-hallway-knock:${id}` };
  }

  const restartMatch = /(?:^|\n)You restarted yourself \([^)]*(?:intent|restart) ([^)\s,]+)/.exec(prompt);

  if (restartMatch?.[1]) {
    const id = restartMatch[1];

    return { customType: "athanor-restart-continuation", field: "intentId", id, turnId: `athanor-restart-continuation:${id}` };
  }

  return null;
}

/**
 * Append `appendixText` trailing after OMP's `<project-context>` segment.
 * Preserves OMP's `string[]` segment array (protecting Anthropic's head cache
 * breakpoint before `<project-context>`) and also handles plain string callers.
 * Returns `undefined` when already present or empty.
 */
export function appendSystemPromptAppendix(
  systemPrompt: string[] | string | undefined | null,
  appendixText: string,
): string[] | string | undefined {
  if (!appendixText.trim()) return undefined;

  if (Array.isArray(systemPrompt)) {
    const present = systemPrompt.some((part) => typeof part === "string" && part.includes(appendixText));

    return present ? undefined : [...systemPrompt, appendixText];
  }

  if (typeof systemPrompt === "string") {
    if (systemPrompt.includes(appendixText)) return undefined;

    return systemPrompt.length > 0 ? `${systemPrompt}\n\n${appendixText}` : appendixText;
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

function patchAnthropicSystem(wire: Record<string, any>, api: string | undefined, appendixText: string): Record<string, any> | undefined {
  if (Array.isArray(wire.system)) {
    if (wire.system.some((block: any) => typeof block?.text === "string" && block.text.includes(appendixText))) {
      return undefined;
    }
    return { ...wire, system: [...wire.system, { type: "text", text: appendixText }] };
  }

  if (typeof wire.system === "string") {
    if (wire.system.includes(appendixText)) return undefined;
    return { ...wire, system: wire.system.length > 0 ? `${wire.system}\n\n${appendixText}` : appendixText };
  }

  if (api === "anthropic-messages") {
    return { ...wire, system: [{ type: "text", text: appendixText }] };
  }

  return undefined;
}

function patchResponsesPayload(wire: Record<string, any>, api: string | undefined, appendixText: string): Record<string, any> | undefined {
  // Chained Codex WebSocket frames carry only delta input; the server already
  // holds the root system prefix unless instructions are sent explicitly.
  if (typeof wire.previous_response_id === "string" && wire.previous_response_id.length > 0) {
    if (typeof wire.instructions !== "string" || wire.instructions.includes(appendixText)) return undefined;
    return { ...wire, instructions: wire.instructions ? `${wire.instructions}\n\n${appendixText}` : appendixText };
  }

  if (typeof wire.instructions === "string" && wire.instructions.includes(appendixText)) return undefined;

  const input = Array.isArray(wire.input) ? wire.input : null;
  let prefixEnd = 0;
  let lastDeveloper: Record<string, any> | null = null;

  if (input) {
    while (prefixEnd < input.length) {
      const item = input[prefixEnd];
      const isSystemRole = item?.role === "developer" || item?.role === "system";
      const isLeadingTools = item?.type === "additional_tools";

      if (!isSystemRole && !isLeadingTools) break;
      if (isSystemRole && contentIncludes(item.content, appendixText)) return undefined;
      if (isSystemRole) lastDeveloper = item;
      prefixEnd += 1;
    }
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

function patchGoogleInstructionField(instruction: unknown, appendixText: string): { changed: boolean; value: unknown } {
  if (typeof instruction === "string") {
    if (instruction.includes(appendixText)) return { changed: false, value: instruction };
    return { changed: true, value: instruction.length > 0 ? `${instruction}\n\n${appendixText}` : appendixText };
  }

  if (instruction && typeof instruction === "object" && Array.isArray((instruction as any).parts)) {
    const parts = (instruction as any).parts as any[];

    if (parts.some((part) => typeof part?.text === "string" && part.text.includes(appendixText))) {
      return { changed: false, value: instruction };
    }

    return { changed: true, value: { ...(instruction as Record<string, unknown>), parts: [...parts, { text: appendixText }] } };
  }

  return { changed: true, value: { parts: [{ text: appendixText }] } };
}

function patchGooglePayload(wire: Record<string, any>, api: string | undefined, appendixText: string): Record<string, any> | undefined {
  if (api === "google-interactions" || typeof wire.system_instruction === "string") {
    if (typeof wire.system_instruction === "string" && wire.system_instruction.includes(appendixText)) {
      return undefined;
    }
    const existing = typeof wire.system_instruction === "string" ? wire.system_instruction : "";
    return { ...wire, system_instruction: existing.length > 0 ? `${existing}\n\n${appendixText}` : appendixText };
  }

  if (wire.config && typeof wire.config === "object" && !Array.isArray(wire.config)) {
    // Gemini refuses systemInstruction alongside explicit cachedContent.
    if (wire.config.cachedContent !== undefined) return undefined;
    if (wire.config.systemInstruction === undefined && api !== "google-generative-ai" && api !== "google-vertex") {
      return undefined;
    }

    const patched = patchGoogleInstructionField(wire.config.systemInstruction, appendixText);

    return patched.changed ? { ...wire, config: { ...wire.config, systemInstruction: patched.value } } : undefined;
  }

  if (wire.systemInstruction !== undefined) {
    const patched = patchGoogleInstructionField(wire.systemInstruction, appendixText);

    return patched.changed ? { ...wire, systemInstruction: patched.value } : undefined;
  }

  if (api === "google-generative-ai" || api === "google-vertex") {
    return { ...wire, config: { systemInstruction: { parts: [{ text: appendixText }] } } };
  }

  return undefined;
}

function patchCompletionsMessages(wire: Record<string, any>, api: string | undefined, appendixText: string): Record<string, any> | undefined {
  if (!Array.isArray(wire.messages)) return undefined;

  let prefixEnd = 0;
  let role: "system" | "developer" = "system";

  while (prefixEnd < wire.messages.length) {
    const message = wire.messages[prefixEnd];

    if (message?.role !== "system" && message?.role !== "developer") break;
    if (contentIncludes(message.content, appendixText)) return undefined;

    role = message.role;
    prefixEnd += 1;
  }

  if (prefixEnd === 0 && api !== "openai-completions") return undefined;

  const appended = { role, content: appendixText };

  return { ...wire, messages: [...wire.messages.slice(0, prefixEnd), appended, ...wire.messages.slice(prefixEnd)] };
}

/**
 * Ensure `appendixText` appears once in the provider wire payload's system
 * channel. Returns a shallow-copied replacement payload only when missing, or
 * `undefined` when already present (strictly idempotent).
 */
export function ensureProviderPayloadAppendix(
  payload: unknown,
  api: string | undefined,
  appendixText: string,
): unknown | undefined {
  if (!appendixText.trim() || !payload || typeof payload !== "object" || Array.isArray(payload)) {
    return undefined;
  }

  const wire = payload as Record<string, any>;

  // Explicit model API wins over field-name heuristics (Google Interactions
  // carries `input[]` alongside `system_instruction`, like OpenAI Responses).
  if (api === "anthropic-messages") return patchAnthropicSystem(wire, api, appendixText);
  if (api === "google-interactions" || api === "google-generative-ai" || api === "google-vertex") {
    return patchGooglePayload(wire, api, appendixText);
  }
  if (api === "openai-codex-responses" || api === "openai-responses" || api === "azure-openai-responses") {
    return patchResponsesPayload(wire, api, appendixText);
  }
  if (api === "openai-completions") return patchCompletionsMessages(wire, api, appendixText);

  if (wire.system !== undefined) return patchAnthropicSystem(wire, api, appendixText);
  if (
    wire.system_instruction !== undefined
    || wire.systemInstruction !== undefined
    || (wire.config && typeof wire.config === "object" && wire.config.systemInstruction !== undefined)
  ) {
    return patchGooglePayload(wire, api, appendixText);
  }
  if (wire.instructions !== undefined || Array.isArray(wire.input)) {
    return patchResponsesPayload(wire, api, appendixText);
  }
  if (Array.isArray(wire.messages)) return patchCompletionsMessages(wire, api, appendixText);

  return undefined;
}
