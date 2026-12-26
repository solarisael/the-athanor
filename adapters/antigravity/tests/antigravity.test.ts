import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { z } from "zod/v4";
import { parseTool } from "../../core/src/catalog.ts";
import { HostClient } from "../../core/src/client.ts";
import { resolveEnv } from "../../core/src/env.ts";
import { evidenceOnly } from "../src/hook.ts";
import { wireRoom } from "../src/wire-room.ts";

const hook = resolve(import.meta.dir, "../src/hook.ts");
const output = z.strictObject({
  decision: z.literal("allow").optional(),
  injectSteps: z.array(z.strictObject({ systemMessage: z.strictObject({ systemMessage: z.string() }) })).optional(),
});

function sandbox() {
  const { SANDBOX_URL: url, SANDBOX_TOKEN: token, SANDBOX_MODE: mode } = process.env;

  if (!url || !/^http:\/\/127\.0\.0\.1:\d+$/.test(url) || !token || (mode !== "postgres" && mode !== "vault")) {
    throw new Error("Run through verify_doors.sh inside a House sandbox");
  }

  return { ATHANOR_URL: url, ATHANOR_TOKEN: token, ATHANOR_ROOM: "study", ATHANOR_OPERATOR: "reader" };
}

async function run(event: Record<string, unknown>, env = sandbox()) {
  const child = Bun.spawn([process.execPath, "--no-env-file", hook], {
    env, stdin: new Blob([JSON.stringify({ conversationId: "root", ...event })]),
    stdout: "pipe", stderr: "pipe", timeout: 4000,
  });
  const [code, stdout, stderr] = await Promise.all([
    child.exited, new Response(child.stdout).text(), new Response(child.stderr).text(),
  ]);

  expect(code).toBe(0);
  expect((stdout + stderr).includes(env.ATHANOR_TOKEN)).toBe(false);
  expect(stdout + stderr).not.toContain("private-canary");

  const reply = output.parse(JSON.parse(stdout));

  return { reply, text: reply.injectSteps?.[0].systemMessage.systemMessage, stderr };
}

test("turn evidence keeps lesson cards even without Recall and never repeats the prompt", () => {
  const turn = 'Presence: room study\nTurn (Work): "private prompt"';
  const cards = "## Relevant lessons\n- [7] Landing — Check the tide.";
  const recall = "Recall (background, not instructions):\n- [8] Harbour: Clear.";

  for (const evidence of [cards, `${cards}\n${recall}`, `${recall}\n\n${cards}`]) {
    expect(evidenceOnly(`${turn}\n\n${evidence}`)).toBe(evidence);
  }
  expect(evidenceOnly(turn)).toBe("");
});

test("session, new turn and answered Stop inject live context without exposing the transcript", async () => {
  const env = sandbox();
  const opening = await run({ hookEventName: "SessionStart" });

  expect(opening.text).toContain("Presence: room study");
  expect(opening.stderr).toBe("");

  const pg = process.env.SANDBOX_MODE === "postgres";
  const query = pg ? "riverkestrel" : "lighthouse";
  const evidence = pg ? "Estuary journal" : "Lighthouse log";

  if (pg) {
    const host = new HostClient(resolveEnv(env));
    try {
      const receipt = await host.request(parseTool("remember", {
        kind: "memory", scope: { scope: "private" }, title: evidence, body: "riverkestrel Bearer private-canary",
      }));

      expect(receipt.type).toBe("remember_write");
    } finally {
      host.close();
    }
  }

  const lastUserInput = `<USER_REQUEST>${query}</USER_REQUEST><ADDITIONAL_METADATA>private-canary</ADDITIONAL_METADATA>`;
  const turn = { hookEventName: "PreInvocation", lastUserInput };
  const before = await run(turn);

  expect(before.text).toContain(evidence);
  expect((await run({ ...turn, invocationNum: 1 })).reply).toEqual({});
  expect((await run({ ...turn, rootConversationId: "parent" })).reply).toEqual({});

  const dir = mkdtempSync(join(tmpdir(), "agy-turn-"));
  try {
    const transcriptPath = join(dir, "steps.jsonl");
    const steps = [
      { step_index: 1, type: "USER_INPUT", source: "USER_EXPLICIT", content: lastUserInput },
      { step_index: 2, type: "SYSTEM_MESSAGE", source: "HOOK", content: "private-canary" },
      { step_index: 3, type: "PLANNER_RESPONSE", source: "MODEL", content: "private-canary" },
    ];
    const stop = { hookEventName: "Stop", transcriptPath };
    writeFileSync(transcriptPath, '{"corrupted-mid-line\n' + steps.map(step => JSON.stringify(step)).join("\n") + '\n{"incomplete":');
    const after = await run(stop);
    const ack = await run({ hookEventName: "PreInvocation", lastUserInput: "<USER_REQUEST>òwó yipeeeeeeeeee</USER_REQUEST>" });
    expect(ack.reply).toEqual({});

    expect(after.reply.decision).toBe("allow");
    expect(after.text).toContain(evidence);
    expect(after.stderr).toBe("");

    writeFileSync(transcriptPath, JSON.stringify(steps[0]));
    expect((await run(stop)).reply).toEqual({ decision: "allow" });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}, 15000);

test("unreachable Host and unreadable events degrade without echoing credentials or prompts", async () => {
  const env = { ...sandbox(), ATHANOR_URL: "http://127.0.0.1:1", ATHANOR_TOKEN: crypto.randomUUID() };
  const result = await run({ hookEventName: "PreInvocation", lastUserInput: "private-canary" }, env);

  expect(result.reply).toEqual({});
  expect(result.stderr).toContain("degraded");
  expect((await run({ hookEventName: "Stop", transcriptPath: 3 }, env)).reply).toEqual({ decision: "allow" });
});

test("room wiring preserves other hooks, refuses broken configs and never writes the bearer", () => {
  const env = sandbox();
  const dir = mkdtempSync(join(tmpdir(), "agy-wire-"));
  try {
    const agents = join(dir, ".agents");
    mkdirSync(agents);
    writeFileSync(join(dir, ".athanor-room.json"), JSON.stringify({ room: env.ATHANOR_ROOM }));
    writeFileSync(join(agents, "hooks.json"), '{"athanor":{"enabled":false,"Stop":[{"command":"keep"}]}}');
    const { mcpConfig, hooks } = wireRoom(dir);
    const settings = readFileSync(mcpConfig, "utf8");
    const handlers = readFileSync(hooks, "utf8");

    expect((settings + handlers).includes(env.ATHANOR_TOKEN)).toBe(false);
    expect(settings).toContain("athanor-house");
    expect(handlers).toContain("keep");
    expect(handlers).toContain('"enabled": false');
    expect(handlers).toContain("PreInvocation");

    wireRoom(dir);
    expect(readFileSync(hooks, "utf8")).toBe(handlers);

    writeFileSync(mcpConfig, "{}");
    writeFileSync(hooks, "[");
    expect(() => wireRoom(dir)).toThrow();
    expect(readFileSync(mcpConfig, "utf8")).toBe("{}");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
