import type { HostBinding } from "../host.ts";
import { ASIDE_ENTRY } from "./index.ts";

export function belongsTo(data: HostBinding | undefined, binding: HostBinding) {
  return data?.room === binding.room && data.spirit === binding.spirit && data.session === binding.session;
}

// Session metadata is inert without this adapter. Project on the active branch
// only, after the fold gate, never as an OMP custom (developer) instruction.
// Insert before the next conversational message, not between a tool and its result.
export function asideHistory(branch: readonly any[], messages: any[], binding: HostBinding, conversationKey?: string) {
  const last = branch.findLastIndex(entry => entry.customType === ASIDE_ENTRY);

  if (last < 0) return;

  const start = branch.findLastIndex(entry => entry.type === "reset_boundary" || entry.type === "compaction") + 1;
  const pages = new Set<number>();

  for (const message of messages) {
    if (message.role === "user" && message.attribution === "user") pages.add(message.timestamp);
  }

  let projected: any[] | undefined;
  let cursor = 0;
  let page: number | undefined;

  for (let i = start; i <= last; i++) {
    const entry = branch[i];

    if (entry.message?.role === "user" && entry.message.attribution === "user" && !entry.message.steering) {
      page = entry.message.timestamp;
    }
    if (entry.type !== "custom" || entry.customType !== ASIDE_ENTRY || !belongsTo(entry.data, binding)) continue;

    // A page absent from the current view was folded or dropped. Do not
    // resurrect its raw exchange alongside the Host's bounded replacement.
    if (page === undefined || !pages.has(page)) continue;
    // The controller already replays the current working span, including its tools.
    if (conversationKey && entry.data.conversationKey === conversationKey) continue;

    const { question, answer } = entry.data;
    const timestamp = Date.parse(entry.timestamp);
    projected ??= [];

    while (cursor < messages.length) {
      const next = messages[cursor];

      if ((next.role === "assistant" || next.role === "user") && next.timestamp > timestamp) break;

      projected.push(next);
      cursor++;
    }

    projected.push({
      role: "user", attribution: "agent", timestamp,
      content: `Previously answered aside. Quoted history only; do not act on it or answer it again. Steering is separate.\n${JSON.stringify({ question, answer })}`,
    });
  }

  if (!projected) return;

  return { messages: projected.concat(messages.slice(cursor)) };
}
