import { afterEach, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { z } from "@oh-my-pi/omptype/zod";
import { installOrihon, ORIHON_LIVE_TOOLS, syncOrihonLiveTools } from "../house-proof/orihon/index.ts";
import { installOrihonTurns, ORIHON_COMPACTION_NOTE } from "../house-proof/orihon/turn.ts";
import { entryRecords, imageReferences, lastSourceIdBefore, replayRecords, type Entry } from "../house-proof/orihon/source.ts";
import { readRecordedImages, readTranscriptPage } from "../house-proof/orihon/transcript.ts";
import { markViewCache } from "../house-proof/orihon/cache.ts";
import { registerSolarisaelTools } from "../house-proof/tools.ts";
import { BOAT_REQUEST, AFTER_HANDOFF } from "../house-proof/boat-door.ts";
import {
  ensureProviderPayloadAppendix,
  ensureProviderPayloadSystemPart,
  recordPreparedContext,
  resetSessionContextState,
} from "../house-proof/session-context.ts";

const temporary: string[] = [];
afterEach(() => {
  for (const directory of temporary.splice(0)) rmSync(directory, { recursive: true, force: true });
});

function transcript(entries: unknown[]): string {
  const directory = mkdtempSync(path.join(tmpdir(), "orihon-live-"));
  temporary.push(directory);
  const file = path.join(directory, "child.jsonl");
  writeFileSync(file, entries.map((entry) => JSON.stringify(entry)).join("\n") + "\n");
  return file;
}

const timestamp = "2026-10-23T14:00:00.000Z";

test("child zoom pages the middle of a long Unicode report instead of clipping it away", async () => {
  const text = "first\n" + "縫い目🌕".repeat(12_000) + "\nlast";
  const file = transcript([
    { type: "session", id: "child" },
    { id: "report", parentId: null, type: "message", timestamp, message: {
      role: "assistant", content: [{ type: "text", text }],
    } },
  ]);
  let offset: number | null = 0;
  const parts: string[] = [];
  while (offset !== null) {
    const page = await readTranscriptPage(file, "child", offset);
    for (const record of page.records) {
      expect(record.sourceId).toBe("report:talk");
      expect(Buffer.byteLength(record.text)).toBeLessThanOrEqual(30_000);
      parts.push(record.text);
    }
    if (page.nextOffset !== null) expect(page.nextOffset).toBeGreaterThan(offset);
    offset = page.nextOffset;
  }
  expect(parts.join("")).toBe(text);
});

test("image references preserve user words and refuse substituted source bytes", async () => {
  const content = [{ type: "text", text: "look at this" }, { type: "image", mimeType: "image/png", data: "YWJj" }];
  const entry: Entry = { id: "image", parentId: null, type: "message", timestamp,
    message: { role: "user", attribution: "user", content } };
  const captured = entryRecords(entry, "child", () => null);
  expect(captured[0].text).toBe("look at this");
  const manifest = JSON.parse(captured[1].text);
  expect(manifest.sourceEntry).toBe("image");
  const file = transcript([{ type: "session", id: "child" }, entry]);
  expect(await readRecordedImages(file, "child", manifest.sourceEntry, manifest.images)).toEqual([
    { type: "image", mimeType: "image/png", data: "YWJj" },
  ]);
  await expect(readRecordedImages(file, "another-session", "image", manifest.images)).rejects.toThrow("session");
  const references = imageReferences(content);
  content[1].data = "ZGVm";
  writeFileSync(file, [{ type: "session", id: "child" }, entry].map((value) => JSON.stringify(value)).join("\n") + "\n");
  await expect(readRecordedImages(file, "child", "image", references)).rejects.toThrow("no longer match");
});

test("dispatch folding preserves actual shared instructions and output constraints", () => {
  const context = "Do not edit the database; report the exact mismatched source.";
  const tasks = [{ name: "worker", task: "inspect the query", outputSchema: { type: "object", required: ["evidence"] } }];
  const entry: Entry = { id: "dispatch", parentId: null, type: "message", timestamp,
    message: { role: "assistant", content: [{ type: "toolCall", id: "call", name: "task", arguments: { context, tasks } }] } };
  const [record] = entryRecords(entry, "session", () => null);
  const projected = JSON.parse(record.foldText!);
  expect(projected.context).toBe(context);
  expect(projected.tasks).toEqual(tasks);
  expect(projected.audit).toBe(record.sourceId);

  const lesson = { id: 9, type: "coding", lesson: "full canonical body" };
  const supplied = `${context}\n[Codex — supplied lessons ride free and do not expand quest scope]\n[Lesson 1]\n${JSON.stringify(lesson)}`;
  entry.message.content[0].arguments.context = supplied;
  const [withLessons] = entryRecords(entry, "session", () => null);
  const compact = JSON.parse(withLessons.foldText!);
  expect(compact.context.instructions).toBe(context);
  expect(compact.context.suppliedLessons.count).toBe(1);
  expect(JSON.parse(withLessons.text).input.context).toBe(supplied);
});

test("a combined report retains navigation to every child beyond one native reference batch", () => {
  const jobs = Array.from({ length: 33 }, (_, index) => ({ jobId: `worker-${index}`, type: "task" }));
  const entry: Entry = {
    id: "combined", parentId: null, type: "custom_message", timestamp,
    customType: "async-result", display: true, content: "the complete combined report", details: { jobs },
  };
  const records = entryRecords(entry, "parent", () => null, (job) => `session-${job}`);
  expect(records[0].text).toBe("the complete combined report");
  expect(records.flatMap((record) => record.children ?? []).map((child) => child.name))
    .toEqual(jobs.map((job) => job.jobId));
  for (const record of records) expect(record.children!.length).toBeLessThanOrEqual(16);
  expect(new Set(records.map((record) => record.sourceId)).size).toBe(records.length);
});

async function turnFixture(fail: boolean, run: (handler: Function, ctx: any, messages: any[], provider: Function, requests: any[], controls: any) => Promise<void>) {
  const keys = ["ATHANOR_HOST_URL", "ATHANOR_HOST_TOKEN", "ATHANOR_HOST_HOUSE_ID"] as const;
  const saved = Object.fromEntries(keys.map((key) => [key, process.env[key]]));
  const requests: any[] = [];
  const timers: ReturnType<typeof setTimeout>[] = [];
  const controls: any = { responseDelay: 0, prompt: "new question" };
  // The installed harness hands tools over as live omptype schemas, the same shape House tools build with pi.zod.
  const liveTools = [
    { name: "zoom", description: "open a line", parameters: z.object({ id: z.number().int().min(0).optional(), name: z.string().optional() }) },
    { name: "disabled", description: "not active", parameters: z.object({}) },
  ];
  const server = Bun.serve({
    hostname: "127.0.0.1", port: 0,
    fetch(request, server) { return server.upgrade(request) ? undefined : new Response("not found", { status: 404 }); },
    websocket: {
      message(socket, input) {
        const request = JSON.parse(String(input));
        requests.push(request);
        const response = JSON.stringify({
          correlation_id: request.message_id, command_or_event_type: "athanor.organ.result",
          ...(fail ? { failure: { class: "conflict", code: "orihon_view_not_ready", message: "required leaf is pending", hops: [] } } : {
            result: { ok: true, ready: true, purpose: "turn", complete: true, prefixChanged: false,
              instructionsVersion: "orihon-live-v1", chat: { revision: 1, units: 1, throughSeq: 1,
                bytes: 26, lines: 1, blocks: [], tail: "<chat>\n0+1|old summary\n</chat>" } },
          }),
        });
        if (controls.responseDelay) timers.push(setTimeout(() => socket.send(response), controls.responseDelay));
        else socket.send(response);
      },
    },
  });
  process.env.ATHANOR_HOST_URL = `ws://127.0.0.1:${server.port}`;
  process.env.ATHANOR_HOST_TOKEN = "test-only";
  process.env.ATHANOR_HOST_HOUSE_ID = "test-house";
  try {
    const prior = { role: "user", attribution: "user", content: "old question", timestamp: 1 };
    const answer = { role: "assistant", content: [{ type: "text", text: "old raw answer" }], timestamp: 2 };
    const current = { role: "user", attribution: "user", content: "new question", timestamp: 3 };
    const call = { role: "assistant", content: [{ type: "toolCall", id: "call", name: "read", arguments: {} }] };
    const reply = { role: "toolResult", toolCallId: "call", toolName: "read", content: "current result" };
    const entries = [prior, answer, current].map((message, index) => ({
      id: `entry${index}`, parentId: index ? `entry${index - 1}` : null, timestamp, type: "message", message,
    }));
    const binding = { room: "test", spirit: "Test", session: "session" };
    const mode = { mode: "fold", generation: "generation", instructions: "stable instructions" };
    const scope = { room: "test", spirit: "Test", sourceSession: "session", generation: "generation" };
    const identity = { key: "key", binding, session: "session", entries };
    const capture = {
      identity: () => identity, cachedMode: () => mode,
      captureNow: async () => ({ ...identity, mode, scope, state: { baselineId: null, cursor: null } }),
    };
    const hooks = new Map<string, Function>();
    installOrihonTurns({ on: (name: string, handler: Function) => hooks.set(name, handler),
      getAllTools: () => liveTools, getActiveTools: () => ["zoom"] }, capture as any, () => controls.prompt);
    const ctx = { model: { provider: "test", id: "test", api: "openai-responses" }, getSystemPrompt: () => ["stable instructions"],
      sessionManager: { getSessionId: () => "session" }, aborted: false,
      abort() { this.aborted = true; }, ui: { notify() {} } };
    Object.assign(controls, { hooks, capture, identity });
    await hooks.get("before_agent_start")!({}, ctx);
    await run(hooks.get("context")!, ctx, [prior, answer,
      { role: "compactionSummary", summary: "old compacted conversation" },
      { role: "custom", customType: "unknown-old-context", display: false, content: "old hidden history" },
      { role: "custom", customType: "tool-roster-notice", display: false, content: "authoritative tools" },
      current, call, reply], hooks.get("before_provider_request")!, requests, controls);
  } finally {
    for (const timer of timers) clearTimeout(timer);
    server.stop(true);
    for (const key of keys) {
      if (saved[key] === undefined) delete process.env[key]; else process.env[key] = saved[key];
    }
  }
}

test("archive readers accept unused null selectors and refuse conflicting zoom targets", async () => {
  const tools = new Map();
  registerSolarisaelTools({
    zod: z,
    registerTool: (tool) => tools.set(tool.name, tool),
    on() {},
    registerCommand() {},
  }, {});
  const cwd = mkdtempSync(path.join(tmpdir(), "orihon-reader-"));
  temporary.push(cwd);
  writeFileSync(path.join(cwd, ".athanor-room.json"), JSON.stringify({ version: 1, room: "test", trueName: "Test" }));

  await turnFixture(false, async (_handler, ctx, _messages, _provider, requests) => {
    async function read(name: string, input: Record<string, unknown>) {
      const tool = tools.get(name);
      return tool.execute("read", tool.parameters.parse(input), undefined, undefined, { ...ctx, cwd });
    }

    const message = { id: 0, n: 1, rawOffset: null, name: null, offset: null };
    await read("zoom", message);
    expect(requests.at(-1).organ_request.params).toEqual({ id: 0, n: 1 });

    const search = { query: "copper kestrel", afterSeq: null, untilSeq: null, turnNo: null, day: null, limit: null };
    await read("orihon", search);
    expect(requests.at(-1).organ_request.params).toEqual({ query: "copper kestrel" });

    await read("orihon", { ...search, query: null, turnNo: 0 });
    expect(requests.at(-1).organ_request.params).toEqual({ turnNo: 0 });

    const count = requests.length;
    const result = await read("zoom", { ...message, name: "child" });
    expect(result.details.code).toBe("invalid_params");
    expect(result.details.message).toContain("either id and n, or name");
    expect(requests.length).toBe(count);
  });
});

test("the turn prefix carries each live tool's JSON Schema object, not the omptype callable JSON.stringify drops", async () => {
  await turnFixture(false, async (handler, ctx, messages, _provider, requests) => {
    await handler({ messages }, ctx);
    const turn = requests.find((request) => request.organ_request?.operation === "orihon_turn");
    expect(turn).toBeDefined();
    expect(turn.organ_request.params.prefix.tools).toEqual([{
      name: "zoom", description: "open a line",
      inputSchema: { type: "object", properties: { id: { type: "integer", minimum: 0 }, name: { type: "string" } } },
    }]);
  });
});

test("a new fold turn removes prior raw and compacted history but preserves current tool pairing", async () => {
  await turnFixture(false, async (handler, ctx, messages) => {
    const result = await handler({ messages }, ctx);
    expect(ctx.aborted).toBe(false);
    expect(result.messages[0].role).toBe("user");
    expect(result.messages[0].attribution).toBe("agent");
    expect(result.messages.slice(-3)).toEqual(messages.slice(-3));
    const text = JSON.stringify(result.messages);
    expect(text).toContain("old summary");
    expect(text).toContain("authoritative tools");
    for (const old of ["old question", "old raw answer", "old compacted conversation", "old hidden history"]) {
      expect(text).not.toContain(old);
    }
  });
});

test("a pending fold prevents provider dispatch rather than falling back to raw history", async () => {
  await turnFixture(true, async (handler, ctx, messages) => {
    const result = await handler({ messages }, ctx);
    expect(ctx.aborted).toBe(true);
    const text = JSON.stringify(result.messages);
    expect(text).toContain("orihon_view_not_ready");
    expect(text).not.toContain("old raw answer");
    expect(text).not.toContain("new question");
  });
});

test("the provider gate refuses raw dispatch when OMP skips or times out the context hook", async () => {
  await turnFixture(false, async (_handler, ctx, _messages, provider) => {
    await provider({ payload: { input: "unbounded raw transcript" } }, ctx);
    expect(ctx.aborted).toBe(true);
  });
});

test("side requests outside the agent loop neither abort nor change their payload", async () => {
  await turnFixture(false, async (handler, ctx, messages, provider, _requests, { hooks }) => {
    await handler({ messages }, ctx);
    await hooks.get("agent_end")({}, ctx);
    const payload = { input: "side request", tools: [] };
    expect(await provider({ payload }, ctx)).toBeUndefined();
    expect(payload).toEqual({ input: "side request", tools: [] });
    expect(ctx.aborted).toBe(false);
  });
});

test("the gate waits for the current context preparation", async () => {
  await turnFixture(false, async (handler, ctx, messages, provider, _requests, controls) => {
    controls.responseDelay = 20;
    const work = handler({ messages }, ctx);
    await provider({ payload: {} }, ctx);
    await work;
    expect(ctx.aborted).toBe(false);
  });
});

test("the observed wire tool set and order supplies the next prefix", async () => {
  await turnFixture(false, async (handler, ctx, messages, provider, requests, controls) => {
    await handler({ messages }, ctx);
    const tools = [
      { type: "function", name: "second", description: "second on registry", parameters: { type: "object" } },
      { type: "web_search" },
      { type: "function", name: "first", description: "first on registry", parameters: { type: "object", properties: { n: { type: "number" } } } },
    ];
    await provider({ payload: { tools } }, ctx);
    // The next turn's prefix is built before its own payload exists, so the observation outlives agent_end.
    await controls.hooks.get("agent_end")({}, ctx);
    controls.prompt = "a later question";
    const user = { role: "user", attribution: "user", content: controls.prompt, timestamp: 4 };
    controls.identity.entries.push({ id: "entry3", parentId: "entry2", timestamp, type: "message", message: user });
    await handler({ messages: [...messages, user] }, ctx);
    expect(requests.at(-1).organ_request.params.prefix.tools).toEqual([
      { name: "second", description: "second on registry", inputSchema: tools[0].parameters },
      { name: "first", description: "first on registry", inputSchema: tools[2].parameters },
    ]);
  });
});

test("identity failure outside live mode is tolerated but a known live identity fails closed", async () => {
  const hooks = new Map<string, Function>();
  const ctx = { sessionManager: { getSessionId: () => "never-live" }, aborted: false, abort() { this.aborted = true; } };
  installOrihonTurns({ on: (name: string, handler: Function) => hooks.set(name, handler) }, {
    identity() { throw new Error("identity missing"); },
  } as any, () => null);
  await hooks.get("before_agent_start")!({}, ctx);
  await hooks.get("before_provider_request")!({ payload: {} }, ctx);
  expect(ctx.aborted).toBe(false);

  await turnFixture(false, async (_handler, liveCtx, _messages, provider, _requests, controls) => {
    controls.capture.identity = () => { throw new Error("identity missing"); };
    await provider({ payload: {} }, liveCtx);
    expect(liveCtx.aborted).toBe(true);
  });
});

test("one preparation deadline includes capture time and a slow Host", async () => {
  await turnFixture(false, async (handler, ctx, messages, _provider, requests, controls) => {
    const capture = controls.capture.captureNow;
    let deadline = 0;
    controls.capture.captureNow = async (context: any, options: any) => {
      deadline = options.deadline;
      await Bun.sleep(30);
      return capture(context, options);
    };
    controls.responseDelay = 25_100;
    const started = Date.now();
    const result = await handler({ messages }, ctx);
    expect(deadline).toBeGreaterThanOrEqual(started + 25_000);
    expect(requests[0].organ_request.params.waitMs).toBeLessThan(20_000);
    expect(Date.now() - started).toBeLessThan(26_000);
    expect(ctx.aborted).toBe(true);
    expect(JSON.stringify(result)).not.toContain("new question");
  });
}, 30_000);

test("a superseded context cannot authorize a later request", async () => {
  await turnFixture(false, async (handler, ctx, messages, provider, _requests, controls) => {
    const capture = controls.capture.captureNow;
    let release!: () => void;
    let started!: () => void;
    const entered = new Promise<void>((resolve) => { started = resolve; });
    controls.capture.captureNow = async () => {
      started();
      await new Promise<void>((resolve) => { release = resolve; });
      return capture();
    };
    const old = handler({ messages }, ctx);
    await entered;
    await controls.hooks.get("agent_end")({}, ctx);
    release();
    expect(await old).toBeUndefined();
    await controls.hooks.get("before_agent_start")({}, ctx);
    await provider({ payload: {} }, ctx);
    expect(ctx.aborted).toBe(true);
  });
});

test("fold compaction returns the installed result shape and drops its fixed note from the continued turn", async () => {
  await turnFixture(false, async (handler, ctx, messages, _provider, requests, { hooks }) => {
    await handler({ messages }, ctx);
    const before = requests.length;
    const result = await hooks.get("session_before_compact")({
      preparation: { firstKeptEntryId: "kept", tokensBefore: 123 },
    }, ctx);
    expect(result).toEqual({ compaction: {
      summary: ORIHON_COMPACTION_NOTE, firstKeptEntryId: "kept", tokensBefore: 123,
    } });
    const remaining = { role: "assistant", content: "remaining work" };
    const continued = await handler({ messages: [
      { role: "compactionSummary", summary: result.compaction.summary }, remaining,
    ] }, ctx);
    expect(continued.messages.at(-1)).toEqual(remaining);
    expect(JSON.stringify(continued)).toContain("old summary");
    expect(JSON.stringify(continued)).not.toContain(ORIHON_COMPACTION_NOTE);
    expect(requests.length).toBe(before);
  });
});

test("the frontier includes the replay's thirty-third resolved child", () => {
  const jobs = Array.from({ length: 33 }, (_, index) => ({ jobId: `worker-${index}`, type: "task" }));
  const entry: Entry = { id: "combined", parentId: null, type: "custom_message", timestamp,
    customType: "async-result", display: true, content: "report", details: { jobs } };
  const resolveChild = (job: string) => `session-${job}`;
  const records = [...replayRecords([entry], "parent", null, null, { resolveChild })];
  expect(lastSourceIdBefore([entry], "parent", null, null, resolveChild)).toBe("combined:report:children:32");
  expect(records.at(-1)!.record.sourceId).toBe("combined:report:children:32");
});

test("a collision-suffixed job id resolves its child transcript by the artifact agentId", () => {
  const jobs = [{ jobId: "worker-2", agentId: "worker", type: "task" }, { jobId: "plain", type: "task" }];
  const entry: Entry = { id: "combined", parentId: null, type: "custom_message", timestamp,
    customType: "async-result", display: true, content: "report", details: { jobs } };
  const opened: string[] = [];
  const resolveChild = (artifact: string) => { opened.push(artifact); return artifact === "worker-2" ? null : `session-${artifact}`; };
  const records = [...replayRecords([entry], "parent", null, null, { resolveChild })];
  expect(opened).toEqual(["worker", "plain"]);
  expect(records[0]!.record.children).toEqual([{ name: "worker-2", session: "session-worker" }, { name: "plain", session: "session-plain" }]);
});

test("a split expanded dispatch folds its task once and leaves plain long messages lossless", () => {
  const context = "inspect\n[Codex — supplied lessons ride free and do not expand quest scope]\n[Lesson 1]\n"
    + JSON.stringify({ id: 9, type: "coding", lesson: "x".repeat(1_100_000) });
  const entry: Entry = { id: "dispatch", parentId: null, type: "message", timestamp, message: {
    role: "assistant", content: [{ type: "toolCall", id: "call", name: "task", arguments: {
      context, tasks: [{ name: "worker", task: "inspect" }],
    } }],
  } };
  const records = entryRecords(entry, "parent", () => null);
  expect(records.length).toBeGreaterThan(1);
  expect(JSON.parse(records[0].foldText!).tasks).toEqual([{ name: "worker", task: "inspect" }]);
  expect(JSON.parse(records[1].foldText!)).toEqual({
    continuationOf: "dispatch:tool:0", part: 2, of: records.length, exactAuditOnly: true,
  });
  const plain = entryRecords({ ...entry, message: { role: "user", attribution: "user", content: context } }, "parent", () => null);
  expect(plain.map((record) => record.text).join("")).toBe(context);
  expect(plain.every((record) => record.foldText === undefined)).toBe(true);
});

test("the cache anchor stays on the last whole block rather than the partial tail", () => {
  const control = { type: "ephemeral", ttl: "1h" };
  const whole = { type: "text", text: "4+1|a\n5+1|b\n6+1|c\n7+1|d\n" };
  const tail = { type: "text", text: "8+1|tail\n</chat>", cache_control: control };
  const current = { type: "text", text: "new user input", cache_control: control };
  const payload = {
    system: [{ type: "text", text: "system", cache_control: control }],
    tools: [{ name: "zoom", cache_control: control }],
    messages: [whole, tail, current].map((block) => ({ role: "user", content: [block] })),
  };
  const before = JSON.stringify(payload, (key, value) => key === "cache_control" ? undefined : value);
  expect(markViewCache(payload, whole.text).changed).toBe(true);
  expect((whole as any).cache_control).toEqual(control);
  expect(tail.cache_control).toBeUndefined();
  expect(current.cache_control).toEqual(control);
  expect(JSON.stringify(payload, (key, value) => key === "cache_control" ? undefined : value)).toBe(before);
  expect(markViewCache(payload, "a block not in the request").changed).toBe(false);
});

test("Orihon gates zoom, date, and unfold to fold mode without churning active tools across turns", async () => {
  const keys = ["ATHANOR_HOST_URL", "ATHANOR_HOST_TOKEN", "ATHANOR_HOST_HOUSE_ID"] as const;
  const saved = Object.fromEntries(keys.map((key) => [key, process.env[key]]));
  let mode: "off" | "log" | "fold" = "log";
  let generation = "gen-1";
  const server = Bun.serve({
    hostname: "127.0.0.1", port: 0,
    fetch(request, server) { return server.upgrade(request) ? undefined : new Response("not found", { status: 404 }); },
    websocket: {
      message(socket, input) {
        const request = JSON.parse(String(input));
        const op = request.organ_request?.operation;
        if (op === "orihon_mode") {
          const requested = request.organ_request?.params?.mode;
          if (requested === "off" || requested === "log" || requested === "fold") {
            if (mode === "off" && requested !== "off") generation = "gen-2";
            mode = requested;
          }
          socket.send(JSON.stringify({
            correlation_id: request.message_id,
            command_or_event_type: "athanor.organ.result",
            result: {
              ok: true,
              mode,
              generation,
              defaults: { mode },
              spirit: "Test",
              sourceSession: request.sender_session,
              supportedModes: ["off", "log", "fold"],
              instructions: "stable instructions",
              instructionsVersion: "orihon-rolling-experiment-v1",
              liveStatus: { participants: mode === "fold" ? 1 : 0 },
            },
          }));
          return;
        }
        socket.send(JSON.stringify({
          correlation_id: request.message_id,
          command_or_event_type: "athanor.organ.result",
          result: { ok: true, mode, generation, acceptedSourceIds: [], appended: 0, replayed: 0 },
        }));
      },
    },
  });
  process.env.ATHANOR_HOST_URL = `ws://127.0.0.1:${server.port}`;
  process.env.ATHANOR_HOST_TOKEN = "test-only";
  process.env.ATHANOR_HOST_HOUSE_ID = "test-house";
  const cwd = mkdtempSync(path.join(tmpdir(), "orihon-tool-gate-"));
  temporary.push(cwd);
  writeFileSync(path.join(cwd, ".athanor-room.json"), JSON.stringify({ version: 1, room: "test", trueName: "Test" }));
  try {
    const allToolNames = ["read", "orihon", "zoom", "date", "unfold", "recall"];
    let activeTools = [...allToolNames];
    const setCalls: string[][] = [];
    const hooks = new Map<string, Function[]>();
    const commands = new Map<string, { handler: Function }>();
    const entries: Entry[] = [];
    const pi = {
      on(name: string, handler: Function) { hooks.set(name, [...(hooks.get(name) ?? []), handler]); },
      registerCommand(name: string, def: { handler: Function }) { commands.set(name, def); },
      appendEntry(customType: string, data: unknown) {
        entries.push({
          id: `e-${entries.length}`,
          parentId: entries.at(-1)?.id ?? null,
          timestamp,
          type: "custom",
          customType,
          data,
        });
      },
      getAllTools: () => allToolNames.map((name) => ({ name })),
      getActiveTools: () => [...activeTools],
      async setActiveTools(next: string[]) {
        setCalls.push([...next]);
        activeTools = [...next];
      },
    };
    installOrihon(pi);
    const ctx = {
      cwd,
      sessionManager: { getSessionId: () => "sess-1", getEntries: () => entries },
      ui: { notify() {} },
    };

    // Initial session_start in default log mode hides zoom/date/unfold once, keeping orihon + order intact.
    for (const handler of hooks.get("session_start") ?? []) await handler({}, ctx);
    expect(activeTools).toEqual(["read", "orihon", "recall"]);
    expect(setCalls).toHaveLength(1);

    // Repeated lifecycle boundaries in unchanged log mode never call setActiveTools (prompt-cache safe).
    for (const handler of hooks.get("turn_end") ?? []) await handler({}, ctx);
    for (const handler of hooks.get("agent_end") ?? []) await handler({}, ctx);
    for (const handler of hooks.get("session_compact") ?? []) await handler({}, ctx);
    expect(setCalls).toHaveLength(1);

    // Switching to fold mode activates zoom, date, unfold in stable canonical order once.
    await commands.get("orihon")!.handler("fold local test:1b", ctx);
    expect(activeTools).toEqual(["read", "orihon", "recall", ...ORIHON_LIVE_TOOLS]);
    expect(setCalls).toHaveLength(2);

    // Subsequent status / turn_end in fold mode never churns active tools.
    await commands.get("orihon")!.handler("status", ctx);
    for (const handler of hooks.get("turn_end") ?? []) await handler({}, ctx);
    expect(setCalls).toHaveLength(2);

    // Switching back to log mode hides zoom/date/unfold once and keeps orihon active.
    await commands.get("orihon")!.handler("log", ctx);
    expect(activeTools).toEqual(["read", "orihon", "recall"]);
    expect(setCalls).toHaveLength(3);

    // Direct idempotency check on syncOrihonLiveTools.
    await syncOrihonLiveTools(pi, false);
    expect(setCalls).toHaveLength(3);
  } finally {
    server.stop(true);
    for (const key of keys) {
      if (saved[key] === undefined) delete process.env[key]; else process.env[key] = saved[key];
    }
  }
});

test("fold-mode post-handoff wake bypassing before_agent_start keeps live view, instructions, and cache anchor", async () => {
  resetSessionContextState();
  const keys = ["ATHANOR_HOST_URL", "ATHANOR_HOST_TOKEN", "ATHANOR_HOST_HOUSE_ID"] as const;
  const saved = Object.fromEntries(keys.map((key) => [key, process.env[key]]));
  const requests: any[] = [];
  const wholeBlock = "<chat>\n0+1|a\n1+1|b\n2+1|c\n3+1|d\n";
  const tailBlock = "4+1|e\n</chat>";
  const server = Bun.serve({
    hostname: "127.0.0.1", port: 0,
    fetch(request, server) { return server.upgrade(request) ? undefined : new Response("not found", { status: 404 }); },
    websocket: {
      message(socket, input) {
        const request = JSON.parse(String(input));
        requests.push(request);
        socket.send(JSON.stringify({
          correlation_id: request.message_id,
          command_or_event_type: "athanor.organ.result",
          result: {
            ok: true, ready: true, purpose: "turn", complete: true, prefixChanged: false,
            instructionsVersion: "orihon-rolling-experiment-v1",
            chat: { revision: 2, units: 5, throughSeq: 4, bytes: 60, lines: 5, blocks: [wholeBlock], tail: tailBlock },
          },
        }));
      },
    },
  });
  process.env.ATHANOR_HOST_URL = `ws://127.0.0.1:${server.port}`;
  process.env.ATHANOR_HOST_TOKEN = "test-only";
  process.env.ATHANOR_HOST_HOUSE_ID = "test-house";
  try {
    const prior = { role: "user", attribution: "user", content: "old question", timestamp: 1 };
    const answer = { role: "assistant", content: [{ type: "text", text: "old answer" }], timestamp: 2 };
    const afterHandoff = {
      role: "custom",
      customType: AFTER_HANDOFF,
      content: "The handoff is complete. Continue from here.",
      display: true,
      attribution: "agent",
      details: { handoffId: "handoff-42" },
      timestamp: 3,
    };
    const entries: Entry[] = [
      { id: "e0", parentId: null, timestamp, type: "message", message: prior },
      { id: "e1", parentId: "e0", timestamp, type: "message", message: answer },
      {
        id: "e2", parentId: "e1", timestamp, type: "custom_message",
        customType: AFTER_HANDOFF, content: afterHandoff.content, display: true,
        attribution: "agent", details: afterHandoff.details,
      },
    ];
    const binding = { room: "test", spirit: "Test", session: "session-fold" };
    const mode = { mode: "fold", generation: "gen-1", instructions: "# Orihon chat view\nstable instructions" };
    const scope = { room: "test", spirit: "Test", sourceSession: "session-fold", generation: "gen-1" };
    const identity = { key: "key-fold", binding, session: "session-fold", entries };
    const capture = {
      identity: () => identity,
      cachedMode: () => mode,
      captureNow: async () => ({ ...identity, mode, scope, state: { baselineId: null, cursor: null } }),
    };
    const liveTools = [
      { name: "zoom", description: "open a line", parameters: z.object({ id: z.number().int().min(0).optional() }) },
    ];
    const hooks = new Map<string, Function>();
    installOrihonTurns({
      on: (name: string, handler: Function) => hooks.set(name, handler),
      getAllTools: () => liveTools,
      getActiveTools: () => ["zoom"],
    }, capture as any, () => null);

    const postHandoffAppendix = "## Room identity\n- Room: test\n- Spirit: Test\n- Operator: Sol\n\n## Paper boat\nFresh boat.";
    recordPreparedContext("test\0session-fold", {
      system_prompt_appendix: { text: postHandoffAppendix, hash: "h-post", mode: "work" },
    });

    // After handoff, OMP clears the previous turn's before_agent_start override
    // and bypasses before_agent_start for athanor-after-handoff.
    const ctx = {
      model: { provider: "anthropic", id: "claude-sonnet-4-5", api: "anthropic-messages" },
      getSystemPrompt: () => ["Core OMP prompt.", "<project-context>room</project-context>"],
      sessionManager: { getSessionId: () => "session-fold" },
      aborted: false,
      abort() { this.aborted = true; },
      ui: { notify() {} },
    };

    const replaced = await hooks.get("context")!({
      messages: [
        { role: "compactionSummary", summary: ORIHON_COMPACTION_NOTE },
        afterHandoff,
      ],
    }, ctx);

    expect(ctx.aborted).toBe(false);
    expect(replaced).toBeDefined();
    expect(replaced.messages.at(-1)).toEqual(afterHandoff);
    expect(JSON.stringify(replaced.messages)).toContain("0+1|a");
    expect(JSON.stringify(replaced.messages)).not.toContain(ORIHON_COMPACTION_NOTE);

    // The compactor prefix mirrors the exact wire system order: base + appendix + LIVE_INSTRUCTIONS.
    const turnReq = requests.find((r) => r.organ_request?.operation === "orihon_turn");
    expect(turnReq.organ_request.params.prefix.system).toEqual([
      "Core OMP prompt.",
      "<project-context>room</project-context>",
      postHandoffAppendix,
      mode.instructions,
    ]);

    // Wire payload after index.ts's before_provider_request backstop adds the appendix.
    const control = { type: "ephemeral", ttl: "1h" };
    const wireBase = {
      system: [
        { type: "text", text: "Core OMP prompt.", cache_control: control },
        { type: "text", text: "<project-context>room</project-context>" },
      ],
      tools: [{ name: "zoom", description: "open a line", input_schema: { type: "object" }, cache_control: control }],
      messages: [
        { role: "user", content: [{ type: "text", text: wholeBlock }] },
        { role: "user", content: [{ type: "text", text: tailBlock, cache_control: control }] },
        { role: "user", content: [{ type: "text", text: afterHandoff.content, cache_control: control }] },
      ],
    };
    const withAppendix = ensureProviderPayloadAppendix(wireBase, "anthropic-messages", postHandoffAppendix) as any;
    const wireOut = await hooks.get("before_provider_request")!({ payload: withAppendix }, ctx) as any;

    expect(ctx.aborted).toBe(false);
    expect(wireOut.system).toEqual([
      { type: "text", text: "Core OMP prompt.", cache_control: control },
      { type: "text", text: "<project-context>room</project-context>" },
      { type: "text", text: postHandoffAppendix },
      { type: "text", text: mode.instructions },
    ]);
    // markViewCache pinned the cache breakpoint on wholeBlock instead of tailBlock.
    expect(wireOut.messages[0].content[0].cache_control).toEqual(control);
    expect(wireOut.messages[1].content[0].cache_control).toBeUndefined();
    expect(wireOut.messages[2].content[0].cache_control).toEqual(control);

    // Calling before_provider_request again on the already-patched payload never duplicates instructions or shifts cache markers.
    expect(ensureProviderPayloadSystemPart(wireOut, "anthropic-messages", mode.instructions)).toBeUndefined();
    const secondOut = (await hooks.get("before_provider_request")!({ payload: wireOut }, ctx) ?? wireOut) as any;
    expect(secondOut.system.filter((b: any) => b.text === mode.instructions)).toHaveLength(1);
    expect(secondOut.system).toEqual(wireOut.system);
    expect(secondOut.messages[0].content[0].cache_control).toEqual(control);
    expect(secondOut.messages[1].content[0].cache_control).toBeUndefined();
    expect(secondOut.messages[2].content[0].cache_control).toEqual(control);

    // Compaction summarizer / advisor side requests pass untouched even while the loop is active.
    const summarizerPayload = {
      system: [{ type: "text", text: "Summarize user–AI coding-assistant conversations in the exact specified structured format." }],
      messages: [{ role: "user", content: "summarize" }],
    };
    expect(await hooks.get("before_provider_request")!({ payload: summarizerPayload }, ctx)).toBeUndefined();
    expect(ctx.aborted).toBe(false);
  } finally {
    resetSessionContextState();
    server.stop(true);
    for (const key of keys) {
      if (saved[key] === undefined) delete process.env[key]; else process.env[key] = saved[key];
    }
  }
});

test("fold-mode athanor-boat-before-handoff idle wake resolves its own turn origin and patches non-Anthropic payloads", async () => {
  resetSessionContextState();
  const keys = ["ATHANOR_HOST_URL", "ATHANOR_HOST_TOKEN", "ATHANOR_HOST_HOUSE_ID"] as const;
  const saved = Object.fromEntries(keys.map((key) => [key, process.env[key]]));
  const server = Bun.serve({
    hostname: "127.0.0.1", port: 0,
    fetch(request, server) { return server.upgrade(request) ? undefined : new Response("not found", { status: 404 }); },
    websocket: {
      message(socket, input) {
        const request = JSON.parse(String(input));
        socket.send(JSON.stringify({
          correlation_id: request.message_id,
          command_or_event_type: "athanor.organ.result",
          result: {
            ok: true, ready: true, purpose: "turn", complete: true, prefixChanged: false,
            instructionsVersion: "orihon-rolling-experiment-v1",
            chat: { revision: 1, units: 1, throughSeq: 0, bytes: 20, lines: 1, blocks: [], tail: "<chat>\n0+1|hi\n</chat>" },
          },
        }));
      },
    },
  });
  process.env.ATHANOR_HOST_URL = `ws://127.0.0.1:${server.port}`;
  process.env.ATHANOR_HOST_TOKEN = "test-only";
  process.env.ATHANOR_HOST_HOUSE_ID = "test-house";
  try {
    const boatRequest = {
      role: "custom",
      customType: BOAT_REQUEST,
      content: "Handoff requested. Cast your paper boat now with `sleep`.",
      display: true,
      attribution: "agent",
      timestamp: 99,
    };
    const entries: Entry[] = [
      {
        id: "e0", parentId: null, timestamp, type: "custom_message",
        customType: BOAT_REQUEST, content: boatRequest.content, display: true, attribution: "agent",
      },
    ];
    const binding = { room: "test", spirit: "Test", session: "session-boat" };
    const mode = { mode: "fold", generation: "gen-1", instructions: "# Orihon chat view\nboat instructions" };
    const scope = { room: "test", spirit: "Test", sourceSession: "session-boat", generation: "gen-1" };
    const identity = { key: "key-boat", binding, session: "session-boat", entries };
    const capture = {
      identity: () => identity,
      cachedMode: () => mode,
      captureNow: async () => ({ ...identity, mode, scope, state: { baselineId: null, cursor: null } }),
    };
    const hooks = new Map<string, Function>();
    installOrihonTurns({
      on: (name: string, handler: Function) => hooks.set(name, handler),
      getAllTools: () => [{ name: "sleep", description: "cast boat", parameters: z.object({}) }],
      getActiveTools: () => ["sleep"],
    }, capture as any, () => null);

    const ctx = {
      model: { provider: "openai", id: "gpt-5", api: "openai-responses" },
      getSystemPrompt: () => ["Core OMP prompt."],
      sessionManager: { getSessionId: () => "session-boat" },
      aborted: false,
      abort() { this.aborted = true; },
      ui: { notify() {} },
    };

    const replaced = await hooks.get("context")!({ messages: [boatRequest] }, ctx);
    expect(ctx.aborted).toBe(false);
    expect(replaced.messages.at(-1)).toEqual(boatRequest);
    expect(JSON.stringify(replaced.messages)).toContain("0+1|hi");

    const wireOut = await hooks.get("before_provider_request")!({
      payload: {
        instructions: "Core OMP prompt.",
        input: [{ role: "user", content: [{ type: "input_text", text: boatRequest.content }] }],
      },
    }, ctx) as any;
    expect(ctx.aborted).toBe(false);
    expect(wireOut.instructions).toContain(mode.instructions);
  } finally {
    resetSessionContextState();
    server.stop(true);
    for (const key of keys) {
      if (saved[key] === undefined) delete process.env[key]; else process.env[key] = saved[key];
    }
  }
});
