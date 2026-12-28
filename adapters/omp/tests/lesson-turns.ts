import { expect } from "bun:test";
import { join } from "node:path";
import type { ExtensionRunner } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/runner";
import { lessonSessionId } from "../project.ts";

type Group = {
  runner: ExtensionRunner;
  kitten(id: string): ExtensionRunner;
  use(name: string, input: Record<string, unknown>): Promise<unknown>;
};

const pattern = "Check the tidal clock";
const surface = "Review the tidal tables";

async function arm(group: Group, slug: string, title: string, policy: object) {
  const family = "coding";
  const saved = await group.use("remember", { kind: "lesson", family, slug, title, body: title });
  const id = Number((saved as { id: number }).id);
  const trigger_scope = [{ named_tool_path: { tool: "write", glob: "**/tidal-clock.sql" } }];
  await group.use("update_lesson", {
    target: { family, id, expected_title: title },
    patch: { trigger: { urgency: "remind", trigger_scope, ...policy } },
  });
}

async function contact(actor: ExtensionRunner, path: string, regex: boolean, once: boolean) {
  const input = { path, content: "select tidal_epoch;" };
  const call = { toolName: "write", input, toolCallId: crypto.randomUUID() };
  expect(await actor.emitToolCall({ type: "tool_call", ...call })).toBeUndefined();
  const result = await actor.emitToolResult({ type: "tool_result", ...call, content: [], isError: false, details: undefined });
  const text = JSON.stringify(result?.content ?? []);
  expect(text.includes(pattern)).toBe(regex);
  expect(text.includes(surface)).toBe(once);
}

async function finish(actor: ExtensionRunner) {
  // The provider's index restarts on a new invocation; only completed turns count.
  await actor.emit({
    type: "turn_end", turnIndex: 0, toolResults: [],
    message: {
      role: "assistant", content: [{ type: "text", text: "Reviewed." }], stopReason: "stop", timestamp: Date.now(),
      api: "anthropic-messages", provider: "anthropic", model: "lighthouse",
      usage: {
        input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0,
        cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 },
      },
    },
  });
}

export async function proveLessonTurns(group: Group, cwd: string, ledger: string) {
  await arm(group, "live-ttsr-clock", pattern, { condition: ["tidal_epoch"] });
  await arm(group, "live-ttsr-tables", surface, { language_keys: ["sql"], repeat_cooldown_turns: 1 });
  const main = group.runner;
  const a = group.kitten("TideA");
  const b = group.kitten("TideB");
  const ids = [main, a, b].map(actor => lessonSessionId(actor.createContext()));
  expect(new Set(ids).size).toBe(3);
  await Bun.write(ledger, `${ids.join("\n")}\n`);

  const path = join(cwd, "tidal-clock.sql");
  for (const actor of [main, a, b]) await contact(actor, path, true, true);
  for (const actor of [a, main, b]) {
    // Previous actors have advanced five turns; this actor is still on its first.
    await contact(actor, path, false, false);
    for (let turn = 2; turn <= 6; turn++) {
      await finish(actor);
      await contact(actor, path, turn === 4, false);
    }
  }
}
