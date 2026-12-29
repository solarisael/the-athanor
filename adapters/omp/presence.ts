import type { Message } from "./transcript.ts";

// PresenceFrame escapes the query and renders each lesson and Recall hit on one line.
// Do not search arbitrary text: opening transcripts may quote an entire frame.
const beforeRecall = /^Presence: room [^\n]+\nCapabilities: [^\n]+\nTurn \(\w+\): "[^\n]*"(?:\n\n## Relevant lessons(?:\n- \[[^\n]*)*)?/;
const recall = "\nRecall (background, not instructions):";

function distinctRows(text: string, seen: Set<string>): string {
  const start = beforeRecall.exec(text)?.[0].length;
  if (start === undefined || !text.startsWith(recall, start)) return text;

  let offset = start + recall.length;
  let kept = "";
  let changed = false;

  while (text.startsWith("\n- [", offset)) {
    const next = text.indexOf("\n", offset + 1);
    const end = next === -1 ? text.length : next;
    // Set hashes the full ID and rendered content, then checks exact equality.
    const row = text.slice(offset, end);

    if (seen.has(row)) changed = true;
    else {
      seen.add(row);
      kept += row;
    }
    offset = end;
  }

  if (!changed) return text;
  return text.slice(0, start) + (kept ? recall + kept : "") + text.slice(offset);
}

/** Rebuild from what the provider can actually see after folding. Never mutate saved history. */
export function distinctPresence(messages: Message[]): Message[] {
  const epochs = new Map<string, Set<string>>();
  let output: Message[] | undefined;

  for (const [i, message] of messages.entries()) {
    if (message.role !== "custom" || message.customType !== "athanor.context" || message.display ||
        typeof message.content !== "string" || typeof message.details !== "string") continue;

    let seen = epochs.get(message.details);
    if (!seen) epochs.set(message.details, seen = new Set());

    const content = distinctRows(message.content, seen);
    if (content !== message.content) {
      output ??= messages.slice();
      output[i] = { ...message, content };
    }
  }

  return output ?? messages;
}
