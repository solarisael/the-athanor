import type { ExtensionContext, TurnEndEvent } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import type { SessionEntry } from "@oh-my-pi/pi-coding-agent/session/session-entries";
import { text } from "../core/src/inputs.ts";
import { fit, maxTurnLength, printable, redact } from "../core/src/turns.ts";
import { foldWindow, markOf, taskFoldThreshold, taskKey, turnEntry, turnOrigin, type Fold, type House, type TurnMark } from "./orihon.ts";
import { spoken, type Message } from "./transcript.ts";

// OMP reloads the extension's whole module graph per child, not just the factory.
const claimsKey = Symbol.for("athanor.omp.task-books");
const shared = globalThis as typeof globalThis & { [claimsKey]?: Set<string> };
const claimed = shared[claimsKey] ??= new Set<string>();
const resumeId = text(128);

type Unit = {
  id: string;
  assistant: Extract<Message, { role: "assistant" }>;
  results: Extract<Message, { role: "toolResult" }>[];
  prompt?: string;
};

/** A batch ends only when all of its calls have matching results. Ignore OMP metadata between them. */
function* units(branch: readonly SessionEntry[], start: number): Generator<Unit> {
  let prompt: string | undefined;
  let batch: Unit | undefined;
  const calls = new Set<string>();
  for (let i = start; i < branch.length; i++) {
    const entry = branch[i];
    if (entry.type !== "message") continue;
    const message = entry.message;
    if (message.role === "user" && message.attribution === "agent" && !message.synthetic) {
      prompt ??= spoken(message.content);
    } else if (message.role === "assistant") {
      if (message.stopReason === "error" || message.stopReason === "aborted") continue;
      calls.clear();
      for (const block of message.content) if (block.type === "toolCall") calls.add(block.id);
      batch = { id: entry.id, assistant: message, results: [], prompt };
    } else if (message.role === "toolResult" && batch && calls.delete(message.toolCallId)) {
      batch.results.push(message);
      batch.id = entry.id;
    }
    if (batch && !calls.size) {
      yield batch;
      batch = undefined;
      prompt = undefined;
    }
  }
}

function render({ assistant, results, prompt }: Unit, token: string) {
  const lines: string[] = [];
  if (prompt) lines.push(`Task: ${prompt}`);
  for (const block of assistant.content) {
    if (block.type === "text") lines.push(`Assistant: ${block.text}`);
    if (block.type === "toolCall") lines.push(`Call ${block.name} (${block.id}): ${JSON.stringify(block.arguments)}`);
  }
  for (const result of results) {
    lines.push(`Result ${result.toolName} (${result.toolCallId}): ${spoken(result.content)}`);
  }
  const safe = lines.map(line => printable(redact(line, token)));
  const fitted = fit(safe, maxTurnLength, "\n\n");
  return {
    text: fitted.join("\n\n"),
    whole: fitted.length === safe.length && fitted.every((line, i) => line === safe[i]),
  };
}

export class TaskBook {
  readonly id: string;
  readonly #resume: boolean;
  readonly #room: string;
  readonly #sessionId: string;
  #through?: string;
  #count = 0;
  #retry = false;
  #recorded = false;
  #closed = false;
  #queue = Promise.resolve();
  fold?: Fold;

  constructor(
    private readonly house: House,
    private readonly ctx: ExtensionContext,
    private readonly append: (mark: TurnMark) => void,
  ) {
    this.#room = house.config.room;
    this.#sessionId = ctx.sessionManager.getSessionId();
    const requested = resumeId.safeParse(process.env.ATHANOR_TASK_BOOK_ID?.trim()).data;
    this.#resume = !!requested && !claimed.has(requested);
    this.id = this.#resume && requested ? requested : `task-${this.#sessionId}`;
    claimed.add(this.id);

    const branch = ctx.sessionManager.getBranch();
    const last = branch.findLast(entry => entry.type === "custom" && entry.customType === turnEntry);
    const mark = last && markOf(last, this.#room, this.id);
    // Never reassign another archive's outstanding messages on a session restart.
    this.#through = last && !mark ? branch.at(-1)?.id : mark?.through;
    if (!mark) this.#mark({});
    const previous = branch.findLast(entry => markOf(entry, this.#room, this.id)?.archived);
    if (previous && mark) {
      this.#recorded = true;
      this.#count = (markOf(previous, this.#room, this.id)?.archived?.seq ?? -1) + 1;
    }
    for (const unit of units(branch, this.#start(branch))) if (unit.results.length) this.#count++;
  }

  #start(branch: readonly SessionEntry[]) {
    return this.#through ? branch.findIndex(entry => entry.id === this.#through) + 1 : 0;
  }

  #mark(fields: Partial<TurnMark>) {
    this.append({ room: this.#room, bookId: this.id, through: this.#through, ...fields });
  }

  start() {
    if (this.#keeps()) return this.#sync(true);
  }

  get readDefault() {
    return this.#recorded || this.#resume ? this.id : undefined;
  }

  recorded(bookId?: string) {
    if (bookId === this.id) this.#recorded = true;
  }

  turn({ message, toolResults }: TurnEndEvent) {
    if (message.role !== "assistant" || message.stopReason === "error" || message.stopReason === "aborted") return;
    if (!toolResults.length) return;
    this.#count++;
    if (this.#count < taskFoldThreshold) return;
    // A failed sync waits for the next stride: OMP waits for this hook, and a hung Host costs a full timeout.
    if (this.#count === taskFoldThreshold || this.#count % foldWindow.tail_units === 0) {
      return this.#sync(false);
    }
  }

  finish() {
    if (this.#keeps()) return this.#sync(false);
    // A short run has no receipts, but a later resume still needs its ownership boundary.
    const branch = this.ctx.sessionManager.getBranch();
    const first = branch[this.#start(branch)];
    if (first) this.#mark({ pendingFrom: first.id });
  }

  close() {
    this.#closed = true;
    claimed.delete(this.id);
  }

  // Whoever resumes a book by name expects even a short run in it.
  #keeps() {
    return this.#resume || this.#count >= taskFoldThreshold;
  }

  #live() {
    return !this.#closed && this.ctx.sessionManager.getSessionId() === this.#sessionId;
  }

  // The task has its own queue: a stalled archive cannot stall a tool or the context hook.
  #sync(resume: boolean) {
    this.#queue = this.#queue.then(async () => {
      if (!this.#live()) return;
      const branch = this.ctx.sessionManager.getBranch();
      let pendingFrom: string | undefined;
      let refresh = resume || this.#retry;
      try {
        if (this.#keeps()) {
          for (const unit of units(branch, this.#start(branch))) {
            pendingFrom = unit.id;
            const { text, whole } = render(unit, this.house.config.token);
            if (!text) continue;
            const last = unit.results.at(-1) ?? unit.assistant;
            const origin = turnOrigin(this.#sessionId, unit, this.house.config.token, last);
            const reply = await this.house.request("orihon_record", { book_id: this.id, text, origin });
            if (!this.#live()) return;
            if (reply.type !== "research" || reply.action !== "orihon_record") throw new Error("Unexpected task receipt");
            this.#through = unit.id;
            this.#mark({ archived: {
              seq: reply.seq, whole, first: taskKey(unit.assistant), last: taskKey(last),
            } });
            pendingFrom = undefined;
            refresh = true;
          }
        }
        if (refresh) await this.#refresh(branch);
        this.#retry = false;
      } catch {
        if (!this.#live()) return;
        if (pendingFrom) this.#mark({ pendingFrom });
        if (!this.#retry) this.ctx.ui.notify("Athanor: task archive unavailable; keeping turns for this book", "warning");
        this.#retry = true;
      }
    });
    return this.#queue;
  }

  async #refresh(branch: readonly SessionEntry[]) {
    const view = await this.house.request("orihon_fold_view", { ...foldWindow, book_id: this.id });
    if (view.type !== "research" || view.action !== "orihon_fold_view") throw new Error("Unexpected task fold");
    if (!this.#live()) return;
    if (this.#resume) this.#count = Math.max(this.#count, view.end);
    if (!view.cut && !this.#resume) {
      this.fold = undefined;
      return;
    }
    const reset = branch.findLast(entry => entry.type === "compaction" || entry.type === "reset_boundary");
    const epoch = `task:${this.id}:${this.#sessionId}:${reset?.id}`;
    const held = this.fold;
    if (held?.epoch !== epoch || held.view.cut !== view.cut || held.view.prefix !== view.prefix) {
      this.fold = { epoch, view, bookId: this.id };
    }
  }
}
