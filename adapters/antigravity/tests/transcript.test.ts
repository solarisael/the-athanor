import { expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pageParts, readBatch, segment, stepKey } from "../src/transcript.ts";

const since = "2026-06-07T00:00:01.000123Z";
const prompt = {
  step_index: 1, created_at: "2026-06-07T00:00:01Z", type: "USER_INPUT", source: "USER_EXPLICIT", status: "DONE", content: "First",
};
const answer = {
  step_index: 2, created_at: "2026-06-07T00:00:02Z", type: "PLANNER_RESPONSE", source: "MODEL", status: "DONE", content: "Ready",
};

test("a turn wholly before switch-on is private; a crossing answer retains just its last earlier prompt", () => {
  const older = { ...prompt, step_index: 0, created_at: "2026-06-07T00:00:00Z", content: "Before" };
  const closed = { ...answer, created_at: prompt.created_at };
  const error = { ...answer, type: "GENERIC" };

  expect(pageParts(segment([older, prompt, closed], {})[0], since)).toEqual([]);
  expect(pageParts(segment([older, prompt, answer], {})[0], since)).toEqual(["User: First", "Assistant: Ready"]);
  expect(pageParts(segment([older, prompt, error], { [stepKey(error)]: "ERROR" })[0], since)).toEqual([]);
});

test("only completed planner answers close pages; canceled prompts stay out of later answers", () => {
  for (const status of ["RUNNING", "INVALID", "ERROR", "CANCELED"]) {
    expect(segment([prompt, { ...answer, status }], {})).toEqual([]);
  }

  const fresh = { ...answer, step_index: 3 };
  const continued = segment([prompt, { ...answer, status: "CANCELED" }, fresh], {});
  expect(pageParts(continued[0])).toEqual(["Assistant: Ready"]);

  const tool = { ...answer, content: "Reading", tool_calls: [{}] };
  const end = { ...fresh, type: "GENERIC", status: "RUNNING", content: "tool output" };
  const interrupted = segment([prompt, tool, end], { [stepKey(end)]: "ERROR" });
  expect(pageParts(interrupted[0])).toEqual(["User: First", "Assistant: Reading"]);
  expect(interrupted[0].interrupted).toBe(true);
  expect(stepKey(interrupted[0].end)).toBe("3:2026-06-07T00:00:02Z");
  expect(segment([prompt, tool, end], { [stepKey(end)]: "USER_CANCELED" })).toEqual([]);
});

test("a cut through a turn is visible on that page only", () => {
  const [cut, whole] = segment([answer, { ...answer, step_index: 3 }], {}, true);

  expect(pageParts(cut)).toEqual(["[shortened: earlier steps exceed the 64 MiB transcript limit]", "Assistant: Ready"]);
  expect(pageParts(whole)).toEqual(["Assistant: Ready"]);
});

test("a split UTF-8 prompt and a system error close one interrupted turn without exposing the error", async () => {
  const dir = mkdtempSync(join(tmpdir(), "agy-error-"));
  const path = join(dir, "transcript.jsonl");
  const long = { ...prompt, content: "<USER_REQUEST>" + "港".repeat(100_000) + "</USER_REQUEST>" };
  const end = { ...answer, type: "ERROR_MESSAGE", source: "SYSTEM", content: "private-canary" };

  try {
    writeFileSync(path, JSON.stringify(long) + "\r\n{broken}\n" + JSON.stringify(end) + '\n{"half":');
    const batch = await readBatch(path, "MAX_INVOCATIONS");

    if (!batch) throw new Error("Missing interruption");
    expect(batch.pages).toHaveLength(1);
    expect(pageParts(batch.pages[0])).toEqual(["User: " + "港".repeat(100_000)]);
    expect(stepKey(batch.pages[0].end)).toBe("2:2026-06-07T00:00:02Z");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("catch-up takes the oldest 16 after the settled step; the next stop drains the remainder", async () => {
  const dir = mkdtempSync(join(tmpdir(), "agy-batch-"));
  const path = join(dir, "transcript.jsonl");
  const more = Array.from({ length: 17 }, (_, index) => ({ ...answer, step_index: index + 3, content: `Result ${index}` }));

  try {
    writeFileSync(path, [prompt, answer, ...more].map(step => JSON.stringify(step)).join("\n"));
    const batch = await readBatch(path, "NO_TOOL_CALL", { settled: stepKey(answer), stops: {} });

    if (!batch) throw new Error("Missing backlog");
    expect(batch.pages.map(page => pageParts(page, since))).toEqual(more.slice(0, 16).map(item => [`Assistant: ${item.content}`]));
    const rest = await readBatch(path, "NO_TOOL_CALL", batch.checkpoint(batch.pages[15].end));
    expect(rest?.pages.map(page => pageParts(page, since))).toEqual([["Assistant: Result 16"]]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("without local history only the newest page is eligible and legacy capture requires a current answer", async () => {
  const dir = mkdtempSync(join(tmpdir(), "agy-gap-"));
  const path = join(dir, "transcript.jsonl");
  const first = { ...answer, step_index: 0, content: "Earlier" };
  const save = (last: unknown) => writeFileSync(path, [first, prompt, last].map(step => JSON.stringify(step)).join("\n") + '\n{bad}\n{"half":');

  try {
    save(answer);
    const batch = await readBatch(path, "NO_TOOL_CALL");
    expect(batch?.pages.flatMap(page => batch.parts(page))).toEqual(["User: First", "Assistant: Ready"]);
    const canceled = await readBatch(path, "USER_CANCELED");
    expect(canceled?.pages.flatMap(page => canceled.parts(page))).toEqual([]);
    save({ ...answer, tool_calls: [{}] });
    for (const reason of ["ERROR", "NO_TOOL_CALL"]) {
      const pending = await readBatch(path, reason);
      expect(pending?.pages.flatMap(page => pending.parts(page))).toEqual([]);
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
