import type { AgentEndEvent, ExtensionContext } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import type { SessionEntry } from "@oh-my-pi/pi-coding-agent/session/session-entries";
import type { PanelState } from "../core/src/mirrors.ts";
import { printable, redact } from "../core/src/turns.ts";

export type Message = AgentEndEvent["messages"][number];

type Assistant = Extract<Message, { role: "assistant" }>;

/** Prompts and their answers, with the messages that open and close them in OMP's context. */
export type Exchange = {
  id: string; assistant: Assistant; said: string[]; first: string; last: string; whole: boolean; interrupted: boolean;
};

export function promptQuery(prompt: string, token: string) {
  const text = printable(redact(prompt, token)).trim();
  // The Host counts Unicode scalars, not UTF-16 code units.
  return text.match(/^.{0,512}/su)?.[0];
}

export function contextMessage(content: string, epoch: string) {
  return { message: { customType: "athanor.context", content, display: false, details: epoch } };
}

export function showStatus(ctx: ExtensionContext, panel: PanelState<string>) {
  switch (panel.state) {
    case "Idle": return ctx.ui.setStatus("athanor", undefined);
    case "Loading": return ctx.ui.setStatus("athanor", "Preparing House context");
    case "Live": return ctx.ui.setStatus("athanor", `Athanor: ${panel.value}`);
    case "Failed": return ctx.ui.setStatus("athanor", panel.reason);
  }
}

/** OMP keeps role and timestamp when it saves a message, reloads it or copies it for a hook. */
export function messageKey({ role, timestamp }: { role: string; timestamp: number }) {
  return `${role}:${timestamp}`;
}

/** The last answer, unless a newer prompt is still waiting for one. */
export function finalAnswer(messages: readonly Message[]) {
  const last = messages.findLast(({ role }) => role === "user" || role === "assistant");

  return last && answer(last);
}

/** On a provider error, keep narration since the last answer. A retry inside the run can still finish normally. */
function narrationStart(entries: readonly SessionEntry[], from: number, end: number) {
  let interrupted = false;
  for (let i = end - 1; i >= from; i--) {
    const entry = entries[i];
    if (entry.type !== "message" || entry.message.role !== "assistant") continue;
    if (!interrupted) {
      if (entry.message.stopReason !== "error") return end;
      interrupted = true;
    } else if (answer(entry.message)) return i + 1;
  }
  return interrupted ? from : end;
}

/** A manual retry continues after a provider error without adding another prompt. */
function followsError(entries: readonly SessionEntry[], from: number) {
  for (let i = from - 1; i >= 0; i--) {
    const entry = entries[i];
    if (entry.type === "message" && entry.message.role === "assistant") return entry.message.stopReason === "error";
  }
  return false;
}

export function finishedAt(message: Message) {
  return message.role === "assistant" ? message.completedAt ?? message.timestamp : message.timestamp;
}

/** Only an answer ends an exchange. A prompt can precede the switch that enables capture. */
function captureStart(entries: readonly SessionEntry[], from: number, end: number, since: number) {
  for (let i = end - 1; i >= from; i--) {
    const entry = entries[i];
    if (entry.type !== "message" || entry.message.role !== "assistant") continue;
    const message = entry.message;
    if (finishedAt(message) <= since && (message.stopReason === "error" || answer(message))) return i + 1;
  }
  return from;
}

/** One page: everything through the last completed answer, or through the provider error that ended the run. */
export function exchange(entries: readonly SessionEntry[], from: number, end: number, since?: string): Exchange | undefined {
  if (since) from = captureStart(entries, from, end, Date.parse(since));
  const narrate = narrationStart(entries, from, end);
  const said: string[] = [];
  let first: string | undefined;
  let retry: boolean | undefined;
  let whole = true;
  let found: Exchange | undefined;
  let completed = 0;

  for (let i = from; i < end; i++) {
    const entry = entries[i];
    const asked = prompt(entry);

    if (asked) {
      first ??= entryKey(entry);
      said.push(`User: ${asked}`);
      continue;
    }
    if (entry.type !== "message" || entry.message.role !== "assistant") continue;

    const assistant = entry.message;
    if (!first) {
      retry ??= followsError(entries, from);
      if (!retry) continue;
      first = messageKey(assistant);
    }
    const interrupted = i >= narrate && assistant.stopReason === "error";
    const answered = answer(assistant);
    const text = answered ?? (i >= narrate && assistant.stopReason !== "aborted" ? spoken(assistant.content) : "");

    if (text) said.push(`Assistant: ${text}`);
    if (answered || (interrupted && said.length)) {
      completed = said.length;
      found = { id: entry.id, assistant, said, first, last: messageKey(assistant), whole: whole && !interrupted, interrupted };
    } else if ((assistant.stopReason === "error" || assistant.stopReason === "aborted") && spoken(assistant.content)) {
      whole = false;
    }
  }

  said.length = completed;
  return found;
}

/** Text that came with a tool call is narration, not an answer. */
function answer(message: Message): string | undefined {
  if (message.role !== "assistant" || (message.stopReason !== "stop" && message.stopReason !== "length")) return undefined;
  if (message.content.some(({ type }) => type === "toolCall")) return undefined;

  return spoken(message.content) || undefined;
}

/** What the operator typed. A skill or shared-session prompt arrives as a displayed custom message. */
function prompt(entry: SessionEntry): string | undefined {
  if (entry.type === "message" && entry.message.role === "user") {
    const { synthetic, attribution, content } = entry.message;

    return synthetic || attribution === "agent" ? undefined : spoken(content);
  }
  if (entry.type !== "custom_message" || !entry.display || entry.attribution !== "user") return undefined;

  const { details, content } = entry;

  // A skill prompt's content holds the whole skill. Its details keep the typed command.
  if (typeof details === "object" && details !== null && "prompt" in details && typeof details.prompt === "string") {
    return details.prompt.trim();
  }

  return spoken(content);
}

function entryKey(entry: SessionEntry) {
  return entry.type === "message"
    ? messageKey(entry.message)
    : messageKey({ role: "custom", timestamp: Date.parse(entry.timestamp) });
}

export function spoken(content: string | readonly { type: string; text?: string }[]): string {
  if (typeof content === "string") return content.trim();

  const parts: string[] = [];
  for (const { type, text } of content) {
    if (type === "text" && text) parts.push(text);
    if (type === "image") parts.push("[image]");
  }

  return parts.join("\n").trim();
}
