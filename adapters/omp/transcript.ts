import type { AgentEndEvent, ExtensionContext } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import type { SessionEntry } from "@oh-my-pi/pi-coding-agent/session/session-entries";
import type { PanelState } from "../core/src/mirrors.ts";

export type Message = AgentEndEvent["messages"][number];

/** Prompts and their answers, with the messages that open and close them in OMP's context. */
export type Exchange = { said: string[]; first: string; last: string; whole: boolean };

const cutMark = "\n[shortened]";

export function redact(text: string, token: string) {
  return text.replaceAll(token, "[redacted]");
}

export function promptQuery(prompt: string, token: string) {
  const text = printable(redact(prompt, token)).trim();
  // The Host counts Unicode scalars, not UTF-16 code units.
  return text.match(/^.{0,512}/su)?.[0];
}

export function contextMessage(content: string) {
  return { message: { customType: "athanor.context", content, display: false } };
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

/** Everything through the last completed answer. A later failure or interruption stays out. */
export function exchange(entries: readonly SessionEntry[]): Exchange | undefined {
  const said: string[] = [];
  let first: string | undefined;
  let whole = true;
  let found: Exchange | undefined;
  let completed = 0;

  for (const entry of entries) {
    const asked = prompt(entry);

    if (asked) {
      first ??= entryKey(entry);
      said.push(`User: ${asked}`);
      continue;
    }
    if (!first || entry.type !== "message" || entry.message.role !== "assistant") continue;

    const { stopReason, content } = entry.message;
    const answered = answer(entry.message);

    if (answered) {
      said.push(`Assistant: ${answered}`);
      completed = said.length;
      found = { said, first, last: messageKey(entry.message), whole };
    } else if ((stopReason === "error" || stopReason === "aborted") && spoken(content)) {
      whole = false;
    }
  }

  said.length = completed;
  return found;
}

/**
 * Shares `budget` characters so that short texts stay whole. Only ends are cut: a secret that
 * loses its beginning would also lose the marker that the archive redacts it by.
 */
export function fit(texts: readonly string[], budget: number, separator = ""): string[] {
  if (!texts.length || budget <= 0) return [];

  // When even the cut marks would overflow, prefer complete recent messages.
  let start = 0;

  if (texts.length * (cutMark.length + separator.length) > budget + separator.length) {
    start = texts.length - 1;
    let remaining = budget - texts[start].length;

    while (start > 0 && remaining >= texts[start - 1].length + separator.length) {
      remaining -= texts[--start].length + separator.length;
    }
  }

  const fitted = texts.slice(start);
  const shortestFirst = [...fitted.keys()].sort((a, b) => fitted[a].length - fitted[b].length);
  let left = budget - (fitted.length - 1) * separator.length;

  for (const [done, index] of shortestFirst.entries()) {
    const share = Math.floor(left / (fitted.length - done));

    if (fitted[index].length > share) {
      const marker = share >= cutMark.length ? cutMark : "";
      fitted[index] = fitted[index].slice(0, share - marker.length).replace(/[\uD800-\uDBFF]$/, "") + marker;
    }

    left -= fitted[index].length;
  }

  return fitted;
}

/** The Host refuses control characters and lone surrogates. */
export function printable(text: string) {
  return text.replace(/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f\p{Cs}]/gu, "\ufffd");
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
