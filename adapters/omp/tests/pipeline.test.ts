import { expect, test } from "bun:test";
import { Pipeline } from "../pipeline.ts";

test("a rejected hook does not release the next stage early or poison shutdown", async () => {
  const pipeline = new Pipeline();
  const seen: string[] = [];
  const tasks = [
    pipeline.run("SessionStart", async () => {
      await Promise.resolve();
      seen.push("start");
    }),
    pipeline.run("PreInvocation", async () => {
      await Promise.resolve();
      seen.push("context");
      throw new Error("context refused");
    }),
    pipeline.run("ToolCall", () => seen.push("tool")),
    pipeline.run("PostTurn", () => seen.push("end")),
    pipeline.run("Shutdown", () => seen.push("close")),
  ];

  const results = await Promise.allSettled(tasks);
  expect(results.map(r => r.status)).toEqual(["fulfilled", "rejected", "fulfilled", "fulfilled", "fulfilled"]);
  expect(seen).toEqual(["start", "context", "tool", "end", "close"]);
  await expect(pipeline.run("ToolCall", () => seen.push("late"))).rejects.toThrow("not active");
  expect(seen).not.toContain("late");
});
