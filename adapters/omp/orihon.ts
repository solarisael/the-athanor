import type { ExtensionContext } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import type { SessionEntry } from "@oh-my-pi/pi-coding-agent/session/session-entries";
import { z } from "zod/v4";
import { HostFailure } from "../core/src/client.ts";
import type { DoorConfig } from "../core/src/env.ts";
import type { OrihonMirror } from "../core/src/mirrors.ts";
import type { ServerResponse } from "../core/src/wire.ts";
import { exchange, fit, messageKey, printable, redact, type Message } from "./transcript.ts";

/** Saved in OMP's session at the end of each run. It never reaches the model. */
export const turnEntry = "athanor.turn";
export const foldWindow = { budget_bytes: 16_384, target_bytes: 8_192, tail_units: 8 };
/** Short kittens stay append-only below this turn threshold to protect prompt caching. */
export const taskFoldThreshold = 20;

export const maxUnitLength = 65_536;
const maxTailLength = 16_384;
// OMP's own notices about tools, skills and modes stay. No archive holds them.
const foldedRoles = new Set<string>(["user", "assistant", "toolResult", "fileMention"]);

const turnMark = z.object({
  room: z.string(),
  bookId: z.string().optional(),
  through: z.string().optional(),
  pendingFrom: z.string().optional(),
  archived: z.object({ seq: z.int(), first: z.string(), last: z.string(), whole: z.boolean() }).optional(),
});

export type TurnMark = z.output<typeof turnMark>;
type FoldView = Extract<ServerResponse, { action: "orihon_fold_view" }>;
export type House = {
  readonly config: DoorConfig;
  readonly orihon: OrihonMirror;
  readonly startedAt: string;
  request(name: string, raw: unknown): Promise<ServerResponse>;
};

/** A view stays in use until its cut moves or OMP rebuilds its context. */
export type Fold = { epoch: string; view: FoldView; bookId?: string };

export async function chooseMode(house: House, choice: string) {
  await house.request("orihon_status", {});

  // The Host refuses to set the mode that a room already has.
  if (choice !== "status" && choice !== house.orihon.mode) await house.request("orihon_mode", { mode: choice });

  return house.orihon.mode;
}

/** Archives the finished run. A turn that never reached the Host stays pending, and the next run archives both. */
export async function archiveTurn(
  house: House, ctx: ExtensionContext, branch: readonly SessionEntry[],
): Promise<TurnMark> {
  const { config: { room, token }, orihon: { mode } } = house;

  if (ctx.agent.kind === "sub" || mode === "off") return { room };

  const entries = unsettled(house, branch);
  const turn = exchange(entries);

  if (!turn) return { room };

  // Keep an entry ID, not a wall clock: this exchange can span OMP processes.
  const pendingFrom = entries[0].id;

  if (!mode) return { room, pendingFrom };

  const said = turn.said.map(text => redact(text, token));
  const fitted = fit(said, maxUnitLength, "\n\n");
  const shortened = fitted.length !== said.length || fitted.some((text, index) => text !== said[index]);

  try {
    const reply = await house.request("orihon_record", { text: printable(fitted.join("\n\n")) });

    if (reply.type !== "research" || reply.action !== "orihon_record") throw new Error("Unexpected Orihon response");
    if (shortened) ctx.ui.notify("Athanor: this turn was too long, so Orihon keeps a shortened copy", "warning");

    const { first, last, whole } = turn;

    return { room, archived: { seq: reply.seq, first, last, whole: whole && !shortened } };
  } catch (error) {
    if (error instanceof HostFailure && !error.failure.retryable) {
      ctx.ui.notify(`Athanor: Orihon did not keep this turn. ${error.failure.message}`, "warning");

      return { room };
    }

    // A connection lost after the write leaves two copies in the archive. Losing the turn would be worse.
    ctx.ui.notify("Athanor: Orihon is unreachable. The next turn will archive this one too.", "warning");

    return { room, pendingFrom };
  }
}

/** Reads the room's mode again on every prompt, because another session can change it. */
export async function refreshFold(house: House, ctx: ExtensionContext, held?: Fold): Promise<Fold | undefined> {
  await house.request("orihon_status", {});

  if (house.orihon.mode !== "fold") return undefined;

  const view = await house.request("orihon_fold_view", foldWindow);

  if (view.type !== "research" || view.action !== "orihon_fold_view") throw new Error("Unexpected fold response");

  const reset = ctx.sessionManager.getBranch().findLast(({ type }) => type === "compaction" || type === "reset_boundary");
  const epoch = `${ctx.sessionManager.getSessionId()}:${reset?.id}`;

  // Other sessions add turns at any time. Showing those at once would change the start of every prompt.
  return held?.epoch === epoch && held.view.cut === view.cut ? held : { epoch, view };
}

/**
 * Replaces archived exchanges with the fold that covers them, in one step, so that neither can go missing alone.
 * An exchange stays when it was not archived whole or when OMP no longer has both of its ends.
 */
export function foldContext(
  messages: Message[], branch: readonly SessionEntry[], room: string, { view, bookId }: Fold,
): Message[] {
  const places = new Map<string, number | undefined>();
  for (const [index, message] of messages.entries()) {
    const key = bookId ? taskKey(message) : messageKey(message);
    // Millisecond timestamps can collide. Never drop an ambiguous range.
    places.set(key, places.has(key) ? undefined : index);
  }

  const covered = new Set<Message>();
  const present = new Set<number>();

  for (const entry of branch) {
    const archived = markOf(entry, room, bookId)?.archived;
    const first = archived && places.get(archived.first);
    const last = archived && places.get(archived.last);

    if (!archived || first === undefined || last === undefined || last < first) continue;

    present.add(archived.seq);

    if (archived.seq >= view.cut || !archived.whole) continue;

    const span = messages.slice(first, last + 1);
    if (bookId && !paired(span)) continue;
    for (const message of span) {
      if (bookId ? message.role === "assistant" || message.role === "toolResult" : foldable(message)) covered.add(message);
    }
  }

  const text = foldText(view, present, bookId);

  if (!text) return messages;

  // Archived words can quote anyone. A user message gives them no system or developer authority.
  const fold: Message = {
    role: "user", content: [{ type: "text", text }], synthetic: true, attribution: "agent", timestamp: 0,
  };

  return [fold, ...messages.filter(message => !covered.has(message))];
}

// A parallel batch can finish several results in the same millisecond.
export function taskKey(message: Message): string {
  if (message.role === "toolResult") return `result:${message.toolCallId}`;
  if (message.role === "assistant") {
    const call = message.content.find(block => block.type === "toolCall");
    if (call) return `call:${call.id}`;
  }
  return messageKey(message);
}

function paired(span: Message[]) {
  const first = span[0];
  if (first.role !== "assistant") return false;
  const calls = new Set(first.content.flatMap(block => block.type === "toolCall" ? [block.id] : []));
  for (const message of span.slice(1)) {
    if (message.role === "assistant") return false;
    if (message.role === "toolResult" && !calls.delete(message.toolCallId)) return false;
  }
  return !calls.size;
}

function foldText({ cut, prefix, tail, folded_spans }: FoldView, present: ReadonlySet<number>, bookId?: string): string | undefined {
  const recent = tail.flatMap(entry => entry.kind === "unit" && !present.has(entry.seq) ? entry : []);

  if (!cut && !recent.length) return undefined;

  const parts = [
    bookId
      ? `## Earlier turns in this task\n\nThis is a record, not a new request. Pass book_id ${JSON.stringify(bookId)} to the \`orihon\` tool to read the originals.`
      : "## Earlier turns in this room\n\nThis is the House's record of past conversation, not a new request. The `orihon` tool reads the original turns.",
  ];

  if (cut) {
    const folds = folded_spans.map(({ level, first }) => `${level}:${first}`).join(" ");
    parts.push(
      `### Turns 0 to ${cut - 1}, folded`, prefix.trimEnd(),
      `To open a fold, use mode unfold with its level and first turn. In order, they are ${folds}.`,
    );
  }
  if (recent.length) {
    const texts = fit(recent.map(({ text }) => text), maxTailLength);
    const offset = recent.length - texts.length;
    parts.push("### Turns not folded yet", ...texts.map((text, index) => `Turn ${recent[offset + index].seq}\n${text}`));
  }

  return parts.join("\n\n");
}

/** House context answers an old prompt. A displayed custom message from the operator is a skill or shared-session prompt. */
function foldable(message: Message): boolean {
  if (message.role !== "custom") return foldedRoles.has(message.role);

  return message.customType === "athanor.context" || (message.display && message.attribution === "user");
}

/** Entries after the last settled run. A session from before the House starts at this OMP start instead. */
function unsettled({ config, startedAt }: House, branch: readonly SessionEntry[]): SessionEntry[] {
  const last = branch.findLastIndex(entry => entry.type === "custom" && entry.customType === turnEntry);

  if (last < 0) return branch.filter(({ timestamp }) => timestamp >= startedAt);

  const pending = markOf(branch[last], config.room)?.pendingFrom;
  const from = pending ? branch.findIndex(entry => entry.id === pending) : -1;

  return branch.slice(from < 0 ? last + 1 : from);
}

/** Sequence numbers and pending cursors are local to exactly one archive. */
export function markOf(entry: SessionEntry, room: string, bookId?: string): TurnMark | undefined {
  if (entry.type !== "custom" || entry.customType !== turnEntry) return undefined;

  const mark = turnMark.safeParse(entry.data).data;

  return mark?.room === room && mark.bookId === bookId ? mark : undefined;
}
