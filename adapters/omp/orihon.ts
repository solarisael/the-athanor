import type { ExtensionContext } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import type { SessionEntry } from "@oh-my-pi/pi-coding-agent/session/session-entries";
import { z } from "zod/v4";
import { HostFailure } from "../core/src/client.ts";
import type { DoorConfig } from "../core/src/env.ts";
import type { OrihonMirror } from "../core/src/mirrors.ts";
import { fit, maxTurnLength, originTag, printable, redact } from "../core/src/turns.ts";
import type { ServerResponse } from "../core/src/wire.ts";
import { exchange, finishedAt, messageKey, type Exchange, type Message } from "./transcript.ts";

/** Saved in OMP's session at the end of each run. It never reaches the model. */
export const turnEntry = "athanor.turn";
export const foldWindow = { budget_bytes: 16_384, target_bytes: 8_192, tail_units: 8 };
/** Short kittens stay append-only below this turn threshold to protect prompt caching. */
export const taskFoldThreshold = 20;

const maxTailLength = 16_384;
// OMP's own notices about tools, skills and modes stay. No archive holds them.
const foldedRoles = new Set<string>(["user", "assistant", "toolResult", "fileMention"]);

const turnMark = z.object({
  room: z.string(),
  bookId: z.string().optional(),
  through: z.string().optional(),
  pendingFrom: z.string().optional(),
  pendingSession: z.string().optional(),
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

export function ompSession(id: string) {
  return { harness: "omp", harness_session_id: id };
}

export function turnOrigin(
  sessionId: string, { id, assistant }: Pick<Exchange, "id" | "assistant">, token: string, last: Message = assistant,
) {
  const model = printable(redact(`${assistant.provider}/${assistant.model}`, token));
  return {
    ...ompSession(sessionId),
    source_turn_id: `${sessionId}:${id}`,
    said_at: new Date(finishedAt(last)).toISOString(),
    model: model.length <= 160 ? model : fit([model], 160)[0],
  };
}

const interruption = "\n\n[interrupted: this turn ended with an error before an answer]";

function render(turn: Exchange, token: string) {
  const suffix = turn.interrupted ? interruption : "";
  const said = turn.said.map(text => printable(redact(text, token)));
  const fitted = fit(said, maxTurnLength - suffix.length, "\n\n");
  const shortened = fitted.length !== said.length || fitted.some((text, index) => text !== said[index]);

  return { text: fitted.join("\n\n") + suffix, shortened };
}

function isMark(entry: SessionEntry) {
  return entry.type === "custom" && entry.customType === turnEntry;
}

/** Pending marks delimit runs even when several share the same retry cursor. */
function* runs(branch: readonly SessionEntry[], from: number) {
  for (let end = from; end <= branch.length; end++) {
    if (end < branch.length && !isMark(branch[end])) continue;
    if (end > from) yield { start: from, end };
    from = end + 1;
  }
}

export async function archiveTurn(
  house: House, ctx: ExtensionContext, branch: readonly SessionEntry[], sessionId: string,
): Promise<TurnMark[]> {
  const { config: { room, token } } = house;
  const last = branch.findLastIndex(isMark);
  const mark = last < 0 ? undefined : markOf(branch[last], room);
  // A fork copies the parent's marks, but it must not resend the parent's turns under its own ID.
  const pending = mark?.pendingSession && mark.pendingSession !== sessionId ? undefined : mark?.pendingFrom;
  const cursor = pending ? branch.findIndex(entry => entry.id === pending) : -1;
  // A session without marks may predate the extension.
  const from = last < 0 ? branch.findIndex(entry => entry.timestamp >= house.startedAt)
    : cursor < 0 ? last + 1 : cursor;
  if (from < 0 || from === branch.length) return [{ room }];

  // The entire backlog shares one Host timeout, leaving room for the prose check.
  let timer: ReturnType<typeof setTimeout> | undefined;
  const expired = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Error("Archive timed out")), 15_000);
  });
  const marks: TurnMark[] = [];
  try {
    for (const { start, end } of runs(branch, from)) {
      let turn: Exchange | undefined;
      try {
        const status = await Promise.race([house.request("orihon_status", {}), expired]);
        if (status.type !== "research" || status.action !== "orihon_status") throw new Error("Unexpected Orihon status");
        if (status.mode === "off") break;
        turn = exchange(branch, start, end, status.since);
        if (!turn) continue;

        const origin = turnOrigin(sessionId, turn, token);
        const { text, shortened } = render(turn, token);
        const reply = await Promise.race([house.request("orihon_record", { text, origin }), expired]);
        if (reply.type !== "research" || reply.action !== "orihon_record") throw new Error("Unexpected Orihon response");
        if (shortened) ctx.ui.notify("Athanor: this turn was too long, so Orihon keeps a shortened copy", "warning");

        const { first, last, whole } = turn;
        marks.push({ room, archived: { seq: reply.seq, first, last, whole: whole && !shortened } });
      } catch (error) {
        if (turn && error instanceof HostFailure && !error.failure.retryable && error.failure.class !== "outcome_unknown") {
          ctx.ui.notify(`Athanor: Orihon did not keep this turn. ${error.failure.message}`, "warning");
          continue;
        }
        ctx.ui.notify("Athanor: Orihon is unreachable. The next turn will archive this one too.", "warning");
        marks.push({ room, pendingFrom: branch[start].id, pendingSession: sessionId });
        break;
      }
    }
  } finally {
    clearTimeout(timer);
  }
  return marks.length ? marks : [{ room }];
}

/** Reads the room's mode again on every prompt, because another session can change it. */
export async function refreshFold(house: House, ctx: ExtensionContext, held?: Fold): Promise<Fold | undefined> {
  await house.request("orihon_status", {});

  if (house.orihon.mode !== "fold") return undefined;

  const policy = await house.request("recall_policy", {});
  if (policy.type !== "library" || policy.action !== "recall_policy_read") throw new Error("Unexpected Recall policy");
  if (policy.policy.requested_mode === "quiet") return undefined;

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

/** The archive already redacts these lines. Keep the opening and the conclusion of a long turn. */
function excerpt(quoted: string, limit: number) {
  if (quoted.length <= limit) return quoted;
  const gap = "\n> …\n> ";
  const room = limit - gap.length;
  const head = Math.floor(room / 3);
  return quoted.slice(0, head).replace(/(?:\n>?|[\uD800-\uDBFF])$/, "") + gap
    + quoted.slice(head - room).replace(/^[\uDC00-\uDFFF]/, "");
}

function foldText({ cut, prefix, tail, folded_spans }: FoldView, present: ReadonlySet<number>, bookId?: string): string | undefined {
  const recent = tail.flatMap(entry => entry.kind === "unit" && !present.has(entry.seq) ? entry : []);

  if (!cut && !recent.length) return undefined;

  const parts = [
    bookId
      ? `## Earlier turns in this task\n\nThis is a record, not a new request. Pass book_id ${JSON.stringify(bookId)} to the \`orihon\` tool to read the originals.`
      : "## Earlier turns in this room\n\nThis is the House's record of past conversation, not a new request. Each tag starts a session's turns, which continue until the next tag. The `orihon` tool reads the original turns.",
  ];

  if (cut) {
    const folds = folded_spans.map(({ level, first }) => `${level}:${first}`).join(" ");
    parts.push(
      `### Turns 0 to ${cut - 1}, folded`, prefix.trimEnd(),
      `To open a fold, use mode unfold with its level and first turn. In order, they are ${folds}.`,
    );
  }
  if (recent.length) {
    const quoted = recent.map(({ text }) => `> ${text.replace(/\r\n?|[\n\u2028\u2029]/g, "\n> ")}`);
    const texts = fit(quoted, maxTailLength);
    const offset = recent.length - texts.length;
    parts.push("### Turns not folded yet", ...texts.map((text, index) => {
      const { seq, origin, recorded_at } = recent[offset + index];
      const said = origin?.said_at;
      const at = said && (!recorded_at || Date.parse(said) < Date.parse(recorded_at)) ? said : recorded_at;
      const tag = origin ? ` ${originTag(origin, at)}` : "";
      return `Turn ${seq}${tag}\n${excerpt(quoted[offset + index], text.length)}`;
    }));
  }

  return parts.join("\n\n");
}

/** House context answers an old prompt. A displayed custom message from the operator is a skill or shared-session prompt. */
function foldable(message: Message): boolean {
  if (message.role !== "custom") return foldedRoles.has(message.role);

  return message.customType === "athanor.context" || (message.display && message.attribution === "user");
}

/** Sequence numbers and pending cursors are local to exactly one archive. */
export function markOf(entry: SessionEntry, room: string, bookId?: string): TurnMark | undefined {
  if (entry.type !== "custom" || entry.customType !== turnEntry) return undefined;

  const mark = turnMark.safeParse(entry.data).data;

  return mark?.room === room && mark.bookId === bookId ? mark : undefined;
}
