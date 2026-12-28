import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { z } from "zod/v4";
import { parseTool } from "../../core/src/catalog.ts";
import { HostClient } from "../../core/src/client.ts";
import { resolveEnv } from "../../core/src/env.ts";
import { maxTurnLength, originTag } from "../../core/src/turns.ts";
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
    cwd: tmpdir(), env: { ...env, PATH: process.env.PATH },
    stdin: new Blob([JSON.stringify({ conversationId: "root", ...event })]),
    stdout: "pipe", stderr: "pipe", timeout: event.hookEventName === "Stop" ? 23_000 : 4000,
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

  const project = "## Project: estuary\n- [12] (start) Soundings";
  for (const evidence of [cards, `${cards}\n${recall}`, `${recall}\n\n${cards}`, `${project}\n\n${cards}`]) {
    expect(evidenceOnly(`${turn}\n\n${evidence}`)).toBe(evidence);
  }
  expect(evidenceOnly(turn)).toBe("");
});

test("session and new turn inject context, but Stop only allows the agent to stop", async () => {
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
      await host.request(parseTool("remember", {
        kind: "lesson", family: "coding", slug: "agy-riverkestrel", title: "Riverkestrel inspection",
        body: "Inspect the downstream bank first.",
      }));
      await host.request(parseTool("remember", {
        kind: "lesson", family: "project", project: "estuary", slug: "agy-estuary", title: "Estuary rules",
        body: "Mark the flood tide.",
      }));
      await host.request(parseTool("set_active_project", { session_id: "parent", project: "estuary" }));
      await host.request(parseTool("remember", {
        kind: "lesson", family: "coding", slug: "agy-topology", title: "Inspect mesh topology",
        body: "Review the normals.", tags: ["specialty-3d"],
      }));
    } finally {
      host.close();
    }
  }

  const lastUserInput = `<USER_REQUEST>${query}</USER_REQUEST><ADDITIONAL_METADATA>private-canary</ADDITIONAL_METADATA>`;
  const turn = { hookEventName: "PreInvocation", lastUserInput };
  const before = await run(turn);

  expect(before.text).toContain(evidence);
  expect((await run({ ...turn, invocationNum: 1 })).reply).toEqual({});
  const childEnv = { ...env, ATHANOR_PROJECT: "estuary" };
  const child = await run({ ...turn, rootConversationId: "other" }, childEnv);

  if (pg) {
    expect(child.text).toContain("Riverkestrel inspection");
    expect(child.text).toContain("Estuary rules");
    expect(child.text).not.toContain(evidence);
    const malformed = await run({ ...turn, rootConversationId: " parent ", specialty: ["3d"], stage: "unknown" });
    expect(malformed.text).toContain("Estuary rules");
    expect(malformed.text).not.toContain("Inspect mesh topology");
    expect(malformed.text).not.toContain(evidence);
    const start = await run({ hookEventName: "SessionStart", rootConversationId: "parent", specialty: "3d" });
    expect(start.text).toContain("Estuary rules");
    expect(start.text).toContain("Inspect mesh topology");
    expect(child.text).not.toContain("Inspect mesh topology");
    expect(start.text).not.toContain("Picked up from other sessions");
  } else {
    expect(child.reply).toEqual({});
  }

  const dir = mkdtempSync(join(tmpdir(), "agy-turn-"));
  try {
    const transcriptPath = join(dir, "steps.jsonl");
    const steps = [
      ask(1, lastUserInput),
      step(2, "SYSTEM_MESSAGE", "HOOK", "private-canary"),
      answer(3, "private-canary"),
    ];
    const stop = { hookEventName: "Stop", transcriptPath };
    writeFileSync(transcriptPath, '{"corrupted-mid-line\n' + steps.map(step => JSON.stringify(step)).join("\n") + '\n{"incomplete":');
    const fallback = await run({ hookEventName: "PreInvocation", transcriptPath });
    expect(fallback.text).toContain(evidence);
    const after = await run(stop);
    const ack = await run({ hookEventName: "PreInvocation", lastUserInput: "<USER_REQUEST>òwó yipeeeeeeeeee</USER_REQUEST>" });
    expect(ack.reply).toEqual({});

    expect(after.reply).toEqual({ decision: "allow" });
    expect(after.stderr).toBe("");

    writeFileSync(transcriptPath, JSON.stringify(steps[0]));
    expect((await run(stop)).reply).toEqual({ decision: "allow" });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}, 15000);

function step(step_index: number, type: string, source: string, content?: string) {
  const created_at = new Date(Date.now() + (60 + step_index) * 1000).toISOString().replace(/\.\d{3}Z$/, "Z");

  return { step_index, type, source, content, status: "DONE", created_at };
}

function ask(index: number, text: string) {
  return step(index, "USER_INPUT", "USER_EXPLICIT", text);
}

function answer(index: number, text: string) {
  return { ...step(index, "PLANNER_RESPONSE", "MODEL", text), model: "transcript-model" };
}

function fixture(dir: string, host: HostClient) {
  const env = { ...sandbox(), ATHANOR_ROOM: "garden" };
  const conversationId = crypto.randomUUID();
  const transcriptPath = join(dir, "transcript.jsonl");
  const event = {
    hookEventName: "Stop", transcriptPath, conversationId, terminationReason: "NO_TOOL_CALL",
    artifactDirectoryPath: dir, modelName: "auto",
  };

  function save(steps: unknown[], full = false) {
    const file = full ? join(dir, "transcript_full.jsonl") : transcriptPath;
    writeFileSync(file, steps.map(item => JSON.stringify(item)).join("\n") + "\n");
  }

  async function stop(extra: Record<string, unknown> = {}) {
    const result = await run({ ...event, ...extra }, env);

    expect(result.reply).toEqual({ decision: "allow" });
    expect(result.stderr).toBe("");
  }

  async function recent(harness_session_id: string = conversationId) {
    const reply = await host.request(parseTool("orihon", {
      mode: "recent", harness: "antigravity", harness_session_id, limit: 32,
    }));

    if (reply.type !== "research" || reply.action !== "orihon_read") throw new Error("Expected recent turns");

    return reply.entries.map(entry => {
      if (entry.kind !== "unit") throw new Error("Expected a turn");

      return entry;
    });
  }

  async function missed(terminationReason = "NO_TOOL_CALL") {
    const failure = await run({ ...event, terminationReason, lastUserInput: "private-canary" }, { ...env, ATHANOR_URL: "http://127.0.0.1:1" });

    expect(failure.reply).toEqual({ decision: "allow" });
    expect(failure.stderr.trim().split("\n")).toHaveLength(1);
    expect(failure.stderr).toContain("degraded");
  }

  const setMode = (mode: string) => host.request(parseTool("orihon_mode", { mode }));

  return { env, conversationId, event, save, stop, missed, recent, setMode };
}

async function capture(check: (room: ReturnType<typeof fixture>) => Promise<void>) {
  const dir = mkdtempSync(join(tmpdir(), "agy-archive-"));
  const host = new HostClient(resolveEnv({ ...sandbox(), ATHANOR_ROOM: "garden" }));
  const room = fixture(dir, host);

  try {
    const status = await host.request(parseTool("orihon_status", {}));

    if (status.type !== "research" || status.action !== "orihon_status") throw new Error("Expected Orihon status");
    if (status.mode !== "log") await room.setMode("log");

    try {
      await check(room);
    } finally {
      if (status.mode !== "log") await room.setMode(status.mode);
    }
  } finally {
    host.close();
    rmSync(dir, { recursive: true, force: true });
  }
}

test("only root conversations archive; replay is exact and a new session picks up the tagged turn", () =>
  capture(async ({ env, conversationId, save, stop, recent }) => {
    const last = answer(6, "The buoy is green.");
    save([
      ask(1, "<USER_REQUEST>Check the buoy.</USER_REQUEST><ADDITIONAL_METADATA>private-canary</ADDITIONAL_METADATA>"),
      { ...answer(2, "private-canary"), tool_calls: [{ name: "look" }] },
      step(3, "SYSTEM_MESSAGE", "HOOK", "private-canary"),
      step(4, "GENERIC", "MODEL", "private-canary"),
      ask(5, "What colour?"), last,
    ]);
    await stop({ rootConversationId: "parent" });
    expect(await recent()).toEqual([]);
    await stop({ rootConversationId: conversationId });
    await stop({ rootConversationId: conversationId });

    const session = { harness: "antigravity", harness_session_id: conversationId };
    const pages = await recent();

    expect(pages).toHaveLength(1);
    expect(pages[0]).toMatchObject({
      text: "User: Check the buoy.\n\nUser: What colour?\n\nAssistant: The buoy is green.",
      origin: { ...session, source_turn_id: `${conversationId}:6:${last.created_at}`, model: last.model },
    });
    expect(Date.parse(pages[0].origin?.said_at ?? "")).toBe(Date.parse(last.created_at));

    const other = crypto.randomUUID();
    const opening = await run({ hookEventName: "SessionStart", conversationId: other }, env);
    expect(opening.text).toContain("## Picked up from other sessions");
    // The Host caps a future harness clock at the recording time.
    expect(opening.text).toContain(originTag(session, pages[0].recorded_at));
    expect(opening.text).toContain("The buoy is green.");
    expect(Buffer.byteLength(opening.text ?? "")).toBeLessThanOrEqual(4096);
    const before = await run({ hookEventName: "PreInvocation", conversationId: other, lastUserInput: "buoy" }, env);
    expect(before.text ?? "").not.toContain("## Picked up from other sessions");

    save([ask(1, "Which side?"), answer(2, "Starboard.")]);
    await stop({ conversationId: other });
    expect((await recent(other))[0].origin?.harness_session_id).toBe(other);
    expect(await recent()).toEqual(pages);
  }));

test("off settles even a transcript clock ahead of the Host across log → off → log", () =>
  capture(async ({ save, setMode, stop, recent }) => {
    const start = [ask(1, "First"), answer(2, "Here.")];
    save(start);
    await stop();
    await setMode("off");
    const gap = [...start, ask(3, "private-canary"), answer(4, "private-canary"), ask(5, "private-canary")];
    save(gap);
    try {
      await stop();
      expect(await recent()).toHaveLength(1);
    } finally {
      await setMode("log");
    }

    await stop();
    save([...gap, ask(6, "Again"), answer(7, "Back.")]);
    await stop();
    expect((await recent()).map(page => page.text)).toEqual([
      "User: First\n\nAssistant: Here.", "User: Again\n\nAssistant: Back.",
    ]);
  }));

test("an interrupted page closes at the last step; later answers do not repeat its prompts", () =>
  capture(async ({ conversationId, save, stop, recent }) => {
    const last = { ...step(4, "GENERIC", "MODEL", "private-canary"), status: "ERROR", error: "private-canary" };
    const partial = [
      ask(1, "Find the chart."), { ...answer(2, "Looking in the drawer."), tool_calls: [{ name: "open" }] },
      step(3, "SYSTEM_MESSAGE", "SYSTEM", "private-canary"), last,
    ];
    save(partial);
    await stop({ terminationReason: "ERROR", error: "private-canary" });
    await stop({ terminationReason: "ERROR" });
    const continued = [...partial, answer(5, "Found it."), answer(6, "It is dated 1910.")];
    save(continued);
    await stop();

    const pages = await recent();
    expect(pages[0].origin?.source_turn_id).toBe(`${conversationId}:4:${last.created_at}`);
    expect(pages[0].origin?.model).toBeUndefined();
    expect(pages.map(page => page.text)).toEqual([
      "User: Find the chart.\n\nAssistant: Looking in the drawer.\n\n[interrupted: this turn ended with an error before an answer]",
      "Assistant: Found it.", "Assistant: It is dated 1910.",
    ]);

    const canceled = [...continued, ask(7, "private-canary")];
    save(canceled);
    await stop({ terminationReason: "USER_CANCELED" });
    expect(await recent()).toEqual(pages);
    save([...canceled, ask(8, "Next"), answer(9, "Yes.")]);
    await stop();
    expect((await recent()).at(-1)?.text).toBe("User: Next\n\nAssistant: Yes.");
  }));

test("a first missed answer is retried; its long model does not block a later model-less answer", () =>
  capture(async ({ save, missed, stop, recent }) => {
    const first = [ask(1, "First"), { ...answer(2, "Ready"), model: "m".repeat(161) }];
    save(first);
    await missed();
    save([...first, ask(3, "Second"), step(4, "PLANNER_RESPONSE", "MODEL", "Done")]);
    await stop();
    await stop();

    const pages = await recent();
    expect(pages.map(page => page.text)).toEqual(["User: First\n\nAssistant: Ready", "User: Second\n\nAssistant: Done"]);
    expect(pages[0].origin?.model).toBe("m".repeat(148) + "\n[shortened]");
    expect(pages[1].origin?.model).toBeUndefined();
  }));

test("an offline error keeps narration and the exact boundary before an unmarked cancel and the next turn", () =>
  capture(async ({ event, save, missed, stop, recent }) => {
    const partial = [
      ask(1, "Which drawer?"), { ...answer(2, "Checking the latch."), tool_calls: [{}] },
      step(3, "GENERIC", "MODEL", "private-canary"),
    ];
    save(partial);
    await missed("ERROR");
    const scratch = join(event.artifactDirectoryPath, "scratch");
    const files = readdirSync(scratch);
    expect(files).toHaveLength(1);
    const checkpoint = readFileSync(join(scratch, files[0]), "utf8");
    expect(checkpoint).not.toContain("private-canary");
    expect(checkpoint).not.toContain("Which drawer?");
    expect(checkpoint).not.toContain("Checking the latch.");

    const canceled = [...partial, ask(4, "private-canary")];
    save(canceled);
    await missed("USER_CANCELED");
    save([...canceled, ask(5, "Next question"), answer(6, "Next answer")]);
    await stop();
    expect((await recent()).map(page => page.text)).toEqual([
      "User: Which drawer?\n\nAssistant: Checking the latch.\n\n[interrupted: this turn ended with an error before an answer]",
      "User: Next question\n\nAssistant: Next answer",
    ]);
  }));

test("a damaged checkpoint restarts at just the newest page, then catches up normally", () =>
  capture(async ({ event, save, stop, recent }) => {
    const first = [ask(1, "One"), answer(2, "Here")];
    save(first);
    await stop();
    const scratch = join(event.artifactDirectoryPath, "scratch");
    writeFileSync(join(scratch, readdirSync(scratch)[0]), '{"settled":');
    const more = [...first, answer(3, "Older"), answer(4, "Newest")];
    save(more);
    await stop();
    save([...more, answer(5, "Follow-up"), answer(6, "Last")]);
    await stop();
    expect((await recent()).map(page => page.text)).toEqual([
      "User: One\n\nAssistant: Here", "Assistant: Newest", "Assistant: Follow-up", "Assistant: Last",
    ]);
  }));

test("a later Stop catches up missed turns in order, then recognizes a rewind", () =>
  capture(async ({ save, missed, stop, recent }) => {
    const start = [ask(1, "Start"), answer(2, "Ready.")];
    save(start);
    await stop();
    const more = [answer(3, "First result"), answer(4, "Second result")];
    save([...start, ...more]);
    await missed();
    await stop();
    expect((await recent()).slice(1).map(page => page.text)).toEqual(["Assistant: First result", "Assistant: Second result"]);

    save([...start, { ...answer(4, "Replacement"), created_at: answer(5, "").created_at }]);
    await stop();
    const pages = await recent();
    expect(pages).toHaveLength(4);
    expect(pages.at(-1)?.text).toBe("Assistant: Replacement");
  }));

test("the full transcript wins; fallback marks truncated text and reads past a large tool result", () =>
  capture(async ({ env, save, stop, recent }) => {
    const start = [
      ask(1, "Beyond the tool."),
      step(2, "GENERIC", "MODEL", "水".repeat(100_000)),
      { ...answer(3, "Only part"), truncated_fields: ["content"] },
    ];
    save(start);
    await stop();
    expect((await recent())[0].text).toBe("User: Beyond the tool.\n\nAssistant: Only part\n[shortened]");

    save([...start, { ...answer(4, "Only part"), truncated_fields: ["content"] }]);
    save([...start, answer(4, "Only part of the story.")], true);
    await stop();
    expect((await recent()).at(-1)?.text).toBe("Assistant: Only part of the story.");

    save([...start, answer(4, "Only part of the story."), ask(5, `Question ${env.ATHANOR_TOKEN}\u0001`), answer(6, "x".repeat(70_000))], true);
    await stop();
    const text = (await recent()).at(-1)?.text ?? "";
    expect(text.includes(env.ATHANOR_TOKEN)).toBe(false);
    expect(text.startsWith("User: Question [redacted]\ufffd\n\nAssistant: ")).toBe(true);
    expect(text.endsWith("[shortened]")).toBe(true);
    expect(text.length).toBe(maxTurnLength);
  }));

test("Stop waits for an answer still being flushed", () =>
  capture(async ({ save, stop, recent }) => {
    const prompt = ask(1, "Waiting");
    save([prompt]);
    const flush = setTimeout(() => save([prompt, answer(2, "Arrived.")]), 250);

    try {
      await stop();
      expect((await recent())[0]?.text).toBe("User: Waiting\n\nAssistant: Arrived.");
    } finally {
      clearTimeout(flush);
    }
  }));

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
