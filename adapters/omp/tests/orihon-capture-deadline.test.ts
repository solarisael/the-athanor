import { afterEach, expect, setSystemTime, spyOn, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { type Entry } from "../house-proof/orihon/source.ts";
import { installOrihon } from "../house-proof/orihon/index.ts";

// Its own file: the real capture pipeline plus a delayed fake Host, kept apart from the
// transcript-stream tests so each gets its own isolate context.
const temporary: string[] = [];
afterEach(() => {
  for (const directory of temporary.splice(0)) rmSync(directory, { recursive: true, force: true });
});

const timestamp = "2026-10-23T14:00:00.000Z";

function captureFixture(reply: (operation: string, send: () => void, disconnect: () => void) => void) {
  const directory = mkdtempSync(path.join(tmpdir(), "orihon-capture-deadline-"));
  temporary.push(directory);
  writeFileSync(path.join(directory, ".athanor-room.json"), JSON.stringify({ room: "probe", trueName: "Probe" }));
  const keys = ["ATHANOR_HOST_URL", "ATHANOR_HOST_TOKEN", "ATHANOR_HOST_HOUSE_ID", "ATHANOR_CLIENT_ROOM_DIR"] as const;
  const saved = Object.fromEntries(keys.map((key) => [key, process.env[key]]));
  const entries: Entry[] = [];
  const requests: any[] = [];
  const hooks = new Map<string, (event: unknown, ctx: unknown) => Promise<void>>();
  const server = Bun.serve({
    hostname: "127.0.0.1", port: 0,
    fetch(request, server) { return server.upgrade(request) ? undefined : new Response("not found", { status: 404 }); },
    websocket: { message(socket, input) {
      const request = JSON.parse(String(input));
      requests.push(request);
      const { operation, params } = request.organ_request;
      const result = operation === "orihon_mode"
        ? { ok: true, mode: "fold", generation: "g", spirit: "Probe", sourceSession: "probe",
          defaults: { mode: "fold" }, supportedModes: ["off", "log", "fold"], instructions: "instructions" }
        : { ok: true, mode: "fold", generation: "g", acceptedSourceIds: params.records.map((record: any) => record.sourceId),
          appended: params.records.length, replayed: 0 };
      // The client closes a timed-out socket; a reply on it would be a send after close.
      reply(operation, () => {
        if (socket.readyState !== 1) return;
        socket.send(JSON.stringify({ correlation_id: request.message_id, command_or_event_type: "athanor.organ.result", result }));
      }, () => socket.close());
    } },
  });
  process.env.ATHANOR_HOST_URL = `ws://127.0.0.1:${server.port}`;
  process.env.ATHANOR_HOST_TOKEN = "test-only";
  process.env.ATHANOR_HOST_HOUSE_ID = "test-house";
  process.env.ATHANOR_CLIENT_ROOM_DIR = directory;
  const ctx = { cwd: directory, sessionManager: { getSessionId: () => "probe", getEntries: () => entries } };
  const capture = installOrihon({
    on(name: string, handler: (event: unknown, ctx: unknown) => Promise<void>) { hooks.set(name, handler); },
    registerCommand() {},
    appendEntry(customType: string, data: unknown) {
      entries.push({ id: `state${entries.length}`, type: "custom", customType, data } as Entry);
    },
  });
  return { capture, ctx, entries, requests, hooks, close() {
    server.stop(true);
    for (const key of keys) {
      if (saved[key] === undefined) delete process.env[key]; else process.env[key] = saved[key];
    }
  } };
}

test("capture batches share their caller deadline through the real capture pipeline", async () => {
  const timers: ReturnType<typeof setTimeout>[] = [];
  const { capture, ctx, entries, requests, close } = captureFixture((operation, send) => {
    timers.push(setTimeout(send, operation === "orihon_mode" ? 20 : 400));
  });
  try {
    await capture.prepare(ctx);
    for (let index = 0; index < 130; index++) {
      entries.push({ id: `user${index}`, parentId: index ? `user${index - 1}` : null, type: "message", timestamp,
        message: { role: "user", attribution: "user", content: `question ${index}` } });
    }
    // 20 ms mode reply + 400 ms first batch leave under 250 ms, so the second batch is refused
    // before it is sent: the deadline stops the pipeline between batches, not inside a socket.
    const started = Date.now();
    let refusal: unknown = null;
    try { await capture.captureNow(ctx, { deadline: started + 600 }); } catch (error) { refusal = error; }
    expect(String(refusal)).toContain("ran out of time");
    expect(Date.now() - started).toBeLessThan(1000);
    // The deadline stops the pipeline between batches: some records were sent, not all 130.
    const captures = requests.filter((request) => request.organ_request.operation === "orihon_capture");
    const sent = captures.reduce((total, request) => total + request.organ_request.params.records.length, 0);
    expect(captures.length).toBeGreaterThanOrEqual(1);
    expect(sent).toBeLessThan(130);
  } finally {
    for (const timer of timers) clearTimeout(timer);
    close();
  }
});

test("turn-end response capture gets fresh request budgets after a long turn and a queued write", async () => {
  let hold: ((send: () => void) => void) | undefined;
  const blocked = new Promise<() => void>((resolve) => { hold = resolve; });
  const { capture, ctx, entries, requests, hooks, close } = captureFixture((operation, send) => {
    if (operation === "orihon_capture" && hold) {
      hold(send);
      hold = undefined;
    } else send();
  });
  const timer = spyOn(globalThis, "setTimeout");
  try {
    await capture.prepare(ctx);
    entries.push({ id: "q", parentId: null, type: "message", timestamp: new Date().toISOString(),
      message: { role: "user", attribution: "user", content: "question" } });
    const earlier = capture.captureNow(ctx);
    const release = await blocked;
    setSystemTime(new Date(Date.now() + 60_000));
    entries.push({ id: "a", parentId: "q", type: "message", timestamp: new Date().toISOString(),
      message: { role: "assistant", content: "answer" } });
    timer.mockClear();
    const queued = hooks.get("turn_end")!({}, ctx);
    await Promise.resolve();
    expect(timer).not.toHaveBeenCalled();
    setSystemTime(new Date(Date.now() + 60_000));
    release();
    await Promise.all([earlier, queued]);

    expect(timer.mock.calls.map(([, ms]) => ms)).toEqual([10_000, 20_000]);
    const writes = requests.filter((request) => request.organ_request.operation === "orihon_capture");
    expect(writes.map((request) => request.organ_request.params.records.map((record: any) => record.sourceId)))
      .toEqual([["q:user"], ["a:talk"]]);
  } finally {
    timer.mockRestore();
    setSystemTime();
    close();
  }
});

test("capture warnings distinguish a failed mode read from a write without a receipt", async () => {
  let disconnectOn = "";
  const { capture, ctx, entries, requests, hooks, close } = captureFixture((operation, send, disconnect) => {
    if (operation === disconnectOn) disconnect(); else send();
  });
  const warnings: string[] = [];
  const session = { ...ctx, ui: { notify(message: string, level: string) { if (level === "warning") warnings.push(message); } } };
  try {
    await capture.prepare(session);
    entries.push({ id: "q", parentId: null, type: "message", timestamp,
      message: { role: "user", attribution: "user", content: "question" } });
    const turnEnd = hooks.get("turn_end")!;
    disconnectOn = "orihon_mode";
    await turnEnd({}, session);
    expect(requests.some((request) => request.organ_request.operation === "orihon_capture")).toBe(false);
    expect(warnings[0]).toContain("no record batch was sent");

    disconnectOn = "orihon_capture";
    await turnEnd({}, session);
    expect(requests.at(-1).organ_request.operation).toBe("orihon_capture");
    expect(warnings[1]).toContain("Native orihon_capture outcome is unknown after dispatch");
  } finally {
    close();
  }
});
