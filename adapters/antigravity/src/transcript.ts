import { dirname, join } from "node:path";
import { z } from "zod/v4";
import { timestamp } from "../../core/src/inputs.ts";

const step = z.object({
  step_index: z.int().nonnegative(),
  created_at: timestamp,
  type: z.string(),
  source: z.string(),
  status: z.string(),
  content: z.string().optional(),
  model: z.string().optional(),
  tool_calls: z.array(z.unknown()).optional(),
  truncated_fields: z.array(z.string()).optional(),
});

const key = z.string().regex(/^\d+:\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?(?:Z|[+-]\d\d:\d\d)$/);
const reason = z.enum(["NO_TOOL_CALL", "USER_CANCELED", "ERROR"]);
export const marks = z.strictObject({ settled: key.optional(), stops: z.record(key, reason) });

export type Marks = z.infer<typeof marks>;
type Step = z.infer<typeof step>;
type Page = { end: Step; messages: Step[]; interrupted: boolean; cut: boolean };

export function userRequest(input: string): string {
  const request = /<USER_REQUEST>([\s\S]*?)<\/USER_REQUEST>/.exec(input);

  if (request) return request[1].trim();

  return input.replace(/^<USER_REQUEST>/, "").split(/<(?:ADDITIONAL_METADATA|USER_SETTINGS_CHANGE|USER_REQUEST)>/, 1)[0].trim();
}

function parse(line: string): Step | undefined {
  let raw: unknown;
  try {
    raw = JSON.parse(line);
  } catch {
    // The last line may still be in flight.
    return;
  }

  return step.safeParse(raw).data;
}

// Keep split lines as bytes until the whole UTF-8 record is available.
async function* backwards(file: Bun.BunFile) {
  const decoder = new TextDecoder();
  const fragments: Uint8Array[] = [];
  let end = file.size;
  const floor = Math.max(0, end - 64 * 1024 * 1024);

  if (!end && !await file.exists()) throw new Error("Missing transcript");

  while (end > floor) {
    const start = Math.max(floor, end - 64 * 1024);
    const bytes = await file.slice(start, end).bytes();
    let right = bytes.length;

    while (right > 0) {
      const left = bytes.lastIndexOf(10, right - 1);
      const line = bytes.subarray(left + 1, right);

      if (left < 0 && start) {
        fragments.push(line);
        break;
      }
      if (line.length || fragments.length) {
        const data = fragments.length ? Buffer.concat([...fragments, line].reverse()) : line;
        const parsed = parse(decoder.decode(data));

        fragments.length = 0;
        if (parsed) yield parsed;
      }
      right = left;
    }
    end = start;
  }
  if (floor) yield null;
}

async function* newestFirst(path: string) {
  const full = Bun.file(join(dirname(path), "transcript_full.jsonl"));
  if (await full.exists()) {
    let found = false;
    for await (const step of backwards(full)) {
      if (!step && !found) break;
      found = true;
      yield step;
    }
    if (found) return;
  }

  // Even a single answer can exceed the read limit. The compact log keeps its key and truncation mark.
  yield* backwards(Bun.file(path));
}

function prompt(step: Step) {
  return step.type === "USER_INPUT" && step.source === "USER_EXPLICIT" && step.status === "DONE";
}

function planner(step: Step) {
  return step.type === "PLANNER_RESPONSE" && step.source === "MODEL";
}

function answer(step: Step) {
  return planner(step) && step.status === "DONE" && !step.tool_calls?.length && !!step.content?.trim();
}

export async function latestPrompt(path: string): Promise<string> {
  for await (const step of newestFirst(path)) {
    if (step && prompt(step) && step.content) return userRequest(step.content);
  }

  return "";
}

export function stepKey(step: Step) {
  return `${step.step_index}:${step.created_at}`;
}

function spoken(step: Step) {
  const body = step.content ?? "";
  const user = prompt(step);
  const text = user ? userRequest(body) : body.trim();

  if (!text) return "";

  const cut = step.truncated_fields?.includes("content") ? "\n[shortened]" : "";

  return `${user ? "User" : "Assistant"}: ${text}${cut}`;
}

export function pageParts(page: Page, since?: string) {
  // Steps have whole seconds. A step in the switch-on second may predate the switch.
  const cutoff = since ? Date.parse(since) : -Infinity;
  const active = (step: Step) => Date.parse(step.created_at) > cutoff;

  if (!active(page.end)) return [];

  const last = page.interrupted ? undefined : page.messages.findLast(prompt);
  const messages = page.messages.filter(item => item === last || active(item));

  if (page.interrupted && !page.cut && !messages.some(prompt)) return [];

  const parts = messages.map(spoken).filter(Boolean);

  if (page.cut) parts.unshift("[shortened: earlier steps exceed the 64 MiB transcript limit]");

  return parts;
}

/** Answers close pages on their own. Only the Stop event distinguishes errors from cancellations. */
export function segment(steps: readonly Step[], stops: Marks["stops"], cut = false): Page[] {
  const pages: Page[] = [];
  let pending: Step[] = [];

  for (const step of steps) {
    if (answer(step)) {
      const messages = pending.filter(prompt);

      messages.push(step);
      pages.push({ end: step, messages, interrupted: false, cut });
    } else if (planner(step) && step.status === "CANCELED") {
      pending = [];
      cut = false;
      continue;
    } else {
      if ((prompt(step) || planner(step) && step.status === "DONE") && step.content?.trim()) pending.push(step);

      const stop = stops[stepKey(step)];
      if (!stop || stop === "NO_TOOL_CALL") continue;
      if (stop === "ERROR") {
        const first = pending.findIndex(prompt);

        if (first >= 0 || cut) {
          pages.push({ end: step, messages: first > 0 ? pending.slice(first) : pending, interrupted: true, cut });
        }
      }
    }
    pending = [];
    cut = false;
  }

  return pages;
}

async function tail(path: string, state?: Marks) {
  const steps: Step[] = [];
  const stops: Marks["stops"] = {};
  let answers = 0;
  let settled: Step | undefined;
  let cut = false;

  for await (const step of newestFirst(path)) {
    if (!step) {
      cut = true;
      break;
    }
    const id = stepKey(step);
    if (id === state?.settled || (!state && answer(step) && ++answers === 2)) {
      settled = step;
      break;
    }
    const stop = state?.stops[id];
    if (stop) stops[id] = stop;
    // Keep tool steps only when they mark a boundary.
    if (stop || !steps.length || prompt(step) || planner(step)) steps.push(step);
  }

  return { steps: steps.reverse(), settled, cut, stops };
}

export async function readBatch(path: string, terminationReason: string, state?: Marks) {
  let batch = await tail(path, state);
  const latest = batch.steps.findLast(item => prompt(item) || answer(item)) ?? batch.settled;

  // Stop can precede the flush of the last answer.
  if (terminationReason === "NO_TOOL_CALL" && (!latest || !answer(latest))) {
    await Bun.sleep(900);
    batch = await tail(path, state);
  }

  const { steps, stops, cut } = batch;
  const last = steps.at(-1);

  if (!last) {
    if (cut) throw new Error("No complete transcript step within the read limit");
    return;
  }

  const known = state?.settled ? !!batch.settled : Object.keys(stops).length > 0;
  const stop = reason.safeParse(terminationReason).data ?? "ERROR";
  const id = stepKey(last);

  if (!stops[id] || stops[id] === "NO_TOOL_CALL") stops[id] = stop;

  const all = segment(steps, stops, cut);
  const pages = known ? all.slice(0, 16) : all.slice(-1);
  const start = known ? batch.settled : all.at(-2)?.end ?? batch.settled;
  const latestMessage = steps.findLast(item => prompt(item) || answer(item));
  const current = stop === "NO_TOOL_CALL" && latestMessage && answer(latestMessage);

  return {
    pages, last, start, more: known && all.length > pages.length,
    parts(page: Page, since?: string) {
      // A legacy room without a switch-on time needs a local mark or a current answer.
      return since || known || current ? pageParts(page, since) : [];
    },
    // A failed request leaves the boundary in place, including an unmarked cancel or provider error.
    checkpoint(through?: Step): Marks {
      const pending: Marks["stops"] = {};
      for (let i = steps.length - 1; i >= 0 && steps[i] !== through; i--) {
        const key = stepKey(steps[i]);
        if (stops[key]) pending[key] = stops[key];
      }

      return { settled: through && stepKey(through), stops: pending };
    },
  };
}
