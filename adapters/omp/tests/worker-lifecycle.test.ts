// Worker lifecycle across the real adapter boundary: OMP event shapes in, the
// real requestOrgan wire to a loopback Host out. The Host here keeps the
// shared worker_lifecycle contract in memory (ownership, one-use tokens,
// idempotent request ids, 40/60 latch, two-request cap, retirement); the
// Rust engine proves the same rules separately against its stores.

import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { Agent } from "@oh-my-pi/pi-agent-core";
import { streamOpenAIResponses } from "@oh-my-pi/pi-ai/providers/openai-responses";
import { buildModel } from "@oh-my-pi/pi-catalog/build";
import { ExtensionToolWrapper } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/wrapper";
import { z } from "zod";

import {
  __workerLifecycleTest,
  installWorkerLifecycle,
  parseEnrollmentMarker,
  workerTaskOrigins,
  WORKER_NOTICE_MESSAGE,
  WORKER_WAKE_MESSAGE,
} from "../house-proof/worker-lifecycle.ts";
import { compactGuMessages } from "../house-proof/swarm-delivery/index.ts";


// ---------------------------------------------------------------------------
// Loopback Host keeping the worker_lifecycle contract
// ---------------------------------------------------------------------------

type Instance = {
  swarmId: string; bookId: string; instanceId: string; tokenHash: string; agentName: string;
  owner: string; bound: string | null; state: string; handoffRequests: number;
  handoff: "none" | "complete" | "incomplete" | "repaired"; settled: string | null;
  predecessorId: string | null; openOps: Set<string>; report: unknown; admission: unknown;
};

class Refusal extends Error {
  constructor(readonly code: string) { super(code); }
}

function lifecycleHost() {
  const books = new Map<string, { owner: string; swarmId: string; entries: any[] }>();
  const instances = new Map<string, Instance>();
  const replies = new Map<string, unknown>();
  const calls: Array<{ session: string; params: any }> = [];
  const queries: Array<{ session: string; room: string; params: any }> = [];
  // onOpen stands in for the Host's familiar lesson door: it may refuse the
  // open before anything binds, or replace the default null delivery.
  const hooks: {
    onPrepare?: (params: any) => void;
    onLessons?: (query: any) => Record<string, unknown>;
    onOpen?: (params: any, kind: string) => Record<string, unknown> | undefined;
  } = {};
  let counter = 0;
  const hash = (token: string) => createHash("sha256").update(token).digest("hex");
  const usable = (instance: Instance) => instance.handoff === "complete" || instance.handoff === "repaired";

  function bound(session: string, bookId: string): Instance {
    const instance = [...instances.values()].find((candidate) => candidate.bound === session && candidate.bookId === bookId);
    if (!instance) throw new Refusal("not_authorized");
    return instance;
  }

  function newInstance(session: string, bookId: string, swarmId: string, params: any, predecessorId: string | null): Instance {
    const instance: Instance = {
      swarmId, bookId, instanceId: `inst-${++counter}`, tokenHash: hash(params.token), agentName: params.agentName,
      owner: session, bound: null, state: "working", handoffRequests: 0, handoff: "none", settled: null,
      predecessorId, openOps: new Set(), report: null, admission: params.admission ?? null,
    };
    instances.set(instance.instanceId, instance);
    return instance;
  }

  function dispatch(session: string, params: any): Record<string, unknown> {
    switch (params.action) {
      case "prepare": {
        hooks.onPrepare?.(params);
        let instance: Instance;
        if (params.predecessor) {
          const prior = instances.get(params.predecessor.instanceId);
          if (!prior || prior.bookId !== params.predecessor.bookId) throw new Refusal("unknown_instance");
          if (books.get(prior.bookId)!.owner !== session) throw new Refusal("parent_only");
          if (prior.state !== "retired") throw new Refusal("predecessor_active");
          if (!usable(prior)) throw new Refusal("handoff_incomplete");
          if ([...instances.values()].some((candidate) => candidate.predecessorId === prior.instanceId)) throw new Refusal("predecessor_superseded");
          instance = newInstance(session, prior.bookId, prior.swarmId, params, prior.instanceId);
        } else {
          const bookId = `book-${++counter}`;
          const swarmId = `swarm-${params.swarmKey}`;
          books.set(bookId, { owner: session, swarmId, entries: [] });
          instance = newInstance(session, bookId, swarmId, params, null);
        }
        return { ok: true, swarmId: instance.swarmId, bookId: instance.bookId, instanceId: instance.instanceId, state: instance.state, token: params.token };
      }
      case "open": {
        const instance = [...instances.values()].find((candidate) => candidate.tokenHash === hash(params.token));
        if (!instance) throw new Refusal("unknown_reservation");
        if (instance.bound && instance.bound !== session) throw new Refusal("reservation_claimed");
        if (instance.agentName !== params.agentName) throw new Refusal("agent_mismatch");
        if (instance.state === "retired") throw new Refusal("instance_retired");
        const kind = instance.bound ? "resume" : instance.predecessorId ? "successor" : "opening";
        const delivered = hooks.onOpen?.(params, kind) ?? { familiarLessons: null };
        instance.bound = session;
        instance.settled = null;
        const predecessor = instance.predecessorId ? instances.get(instance.predecessorId) : null;
        return {
          ok: true, swarmId: instance.swarmId, bookId: instance.bookId, instanceId: instance.instanceId, state: instance.state,
          wake: { kind, text: predecessor ? `handoff: ${JSON.stringify(predecessor.report)}` : `${kind} ${instance.instanceId}` },
          lastSequence: books.get(instance.bookId)!.entries.length, handoffRequests: instance.handoffRequests,
          pendingOperations: [...instance.openOps].map((operationId) => ({ operationId, instanceId: instance.instanceId })),
          admission: instance.admission,
          ...delivered,
        };
      }
      case "observe": {
        const worker = bound(session, params.bookId);
        if (worker.state === "retired") throw new Refusal("instance_retired");
        if (!(params.contextWindow > 0)) throw new Refusal("usage_invalid");
        const share = params.tokens / params.contextWindow;
        let warn = false;
        if (worker.state === "working" && share >= 0.4) { worker.state = "wrapping"; warn = true; }
        if ((worker.state === "working" || worker.state === "wrapping") && share >= 0.6) worker.state = "handoff_only";
        let retireRequired = false;
        if (worker.state === "handoff_only" && params.requestStarted === true) {
          if (worker.handoffRequests >= 2) retireRequired = true;
          else worker.handoffRequests += 1;
        }
        return { ok: true, state: worker.state, warn, handoffRequests: worker.handoffRequests, remainingRequests: 2 - worker.handoffRequests, retireRequired };
      }
      case "append": {
        const book = books.get(params.bookId);
        if (!book) throw new Refusal("unknown_book");
        let instanceId = "parent";
        if (book.owner === session) {
          if (params.kind !== "evidence" && params.kind !== "briefing") throw new Refusal("kind_not_allowed");
        } else {
          const worker = bound(session, params.bookId);
          if (worker.state === "retired") throw new Refusal("instance_retired");
          if (params.kind === "tool-start") worker.openOps.add(params.operationId);
          else if (params.kind === "tool-end") {
            if (!worker.openOps.delete(params.operationId)) throw new Refusal("unknown_operation");
          } else if (params.kind !== "note" && params.kind !== "message") throw new Refusal("kind_not_allowed");
          instanceId = worker.instanceId;
        }
        book.entries.push({ sequence: book.entries.length + 1, instanceId, kind: params.kind, body: params.body, operationId: params.operationId });
        return { ok: true, sequence: book.entries.length };
      }
      case "checkpoint": {
        const worker = bound(session, params.bookId);
        if (worker.state === "retired") throw new Refusal("instance_retired");
        worker.report = params.report;
        if (worker.state === "handoff_only" || params.terminal === true) {
          worker.state = "retired";
          worker.handoff = "complete";
        }
        return { ok: true, state: worker.state, instanceId: worker.instanceId, bookId: worker.bookId, handoffComplete: usable(worker) };
      }
      case "settle": {
        const instance = instances.get(params.instanceId);
        if (!instance) throw new Refusal("unknown_instance");
        if (instance.owner !== session && instance.bound !== session) throw new Refusal("not_authorized");
        if (instance.state !== "retired") {
          if (params.outcome === "failed" || params.outcome === "aborted") {
            const book = books.get(instance.bookId);
            const hasEntries = Boolean(book?.entries.length);
            const completeBeforeRequest = params.beforeFirstRequest === true && !hasEntries;

            instance.state = "retired";
            instance.handoff = completeBeforeRequest ? "complete" : "incomplete";
            instance.report = completeBeforeRequest
              ? { summary: "no request sent, no tool call" }
              : (params.report ?? null);
          } else {
            instance.settled = "completed";
          }
        }
        return { ok: true, state: instance.state, handoffComplete: usable(instance), bookId: instance.bookId, instanceId: instance.instanceId };
      }
      case "read": {
        const book = books.get(params.bookId);
        if (!book) throw new Refusal("unknown_book");
        const member = [...instances.values()].some((candidate) => candidate.bookId === params.bookId && candidate.bound === session);
        if (book.owner !== session && !member) throw new Refusal("not_authorized");
        const entries = book.entries.filter((entry) => entry.sequence > (params.after ?? 0)).slice(0, params.limit);
        return { ok: true, entries, nextSequence: entries.at(-1)?.sequence ?? params.after ?? 0 };
      }
      case "repair": {
        const instance = instances.get(params.instanceId);
        if (!instance || instance.owner !== session) throw new Refusal("parent_only");
        if (instance.state !== "retired" || instance.handoff !== "incomplete") throw new Refusal("repair_not_needed");
        instance.handoff = "repaired";
        instance.report = params.report;
        return { ok: true, state: instance.state, bookId: instance.bookId, instanceId: instance.instanceId, handoffComplete: true };
      }
      default:
        throw new Refusal("unsupported_action");
    }
  }

  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    fetch(request, server) {
      if (server.upgrade(request, { data: {} })) return;
      return new Response("WebSocket required", { status: 400 });
    },
    websocket: {
      message(socket, data) {
        const envelope = JSON.parse(String(data));
        const { operation, params } = envelope.organ_request;
        const session = envelope.sender_session;
        const reply = (body: Record<string, unknown>) => socket.send(JSON.stringify({
          command_or_event_type: "athanor.organ.result", correlation_id: envelope.message_id, ...body,
        }));
        if (operation === "lesson_query" && hooks.onLessons) {
          queries.push({ session, room: envelope.sender_room, params });
          return reply({ result: hooks.onLessons(params) });
        }
        if (operation !== "worker_lifecycle") return reply({ failure: { class: "input_refused", code: "unexpected_operation", message: operation, hops: [] } });
        calls.push({ session, params });
        const key = `${session}\0${params.requestId}`;
        try {
          if (!replies.has(key)) replies.set(key, dispatch(session, params));
          reply({ result: replies.get(key) });
        } catch (error) {
          const code = error instanceof Refusal ? error.code : "internal";
          reply({ failure: { class: code === "internal" ? "internal" : "conflict", code, message: `worker_lifecycle refused: ${code}`, hops: [] } });
        }
      },
    },
  });
  return { server, books, instances, calls, queries, hooks, actions: (action: string) => calls.filter((call) => call.params.action === action) };
}

// ---------------------------------------------------------------------------
// OMP sessions: one adapter registration per session, as OMP rebinds factories
// ---------------------------------------------------------------------------

type Listener = (payload: unknown) => void;
const bus = new Map<string, Listener[]>();
const events = {
  on(name: string, listener: Listener) {
    bus.set(name, [...(bus.get(name) ?? []), listener]);
    return () => bus.set(name, (bus.get(name) ?? []).filter((candidate) => candidate !== listener));
  },
  emit(name: string, payload: unknown) {
    for (const listener of bus.get(name) ?? []) listener(payload);
  },
};

const TEST_ROOT = realpathSync(mkdtempSync(path.join(tmpdir(), "athanor-worker-lifecycle-")));
const ROOM_DIR = path.join(TEST_ROOT, "lifecycle-room");

function ompSession(id: string, agent: Record<string, unknown> | null, entries: any[] = [], cwd = ROOM_DIR) {
  const handlers = new Map<string, Array<(event: any, ctx: any) => unknown>>();
  const tools = new Map<string, any>();
  const sent: any[] = [];
  const state = { usage: { tokens: 10, contextWindow: 128_000 } as any, aborted: 0 };
  const pi = {
    zod: z,
    events,
    on(name: string, handler: (event: any, ctx: any) => unknown) {
      handlers.set(name, [...(handlers.get(name) ?? []), handler]);
    },
    appendEntry(customType: string, data: unknown) {
      entries.push({ type: "custom", customType, data: structuredClone(data) });
    },
    sendMessage(message: unknown, options: unknown) {
      sent.push({ message, options });
    },
    registerTool(tool: any) {
      tools.set(tool.name, tool);
    },
  };
  installWorkerLifecycle(pi);
  const ctx = {
    cwd,
    ...(agent ? { agent } : {}),
    sessionManager: {
      getSessionId: () => id, getEntries: () => entries, getSessionFile: () => path.join(ROOM_DIR, `${id}.jsonl`),
      getArtifactsDir: () => path.join(TEST_ROOT, "artifacts", id),
    },
    model: { api: "openai-responses", contextWindow: 128_000, maxTokens: 1_024 },
    getContextUsage: () => state.usage,
    abort: () => { state.aborted += 1; },
  };
  async function emit(name: string, event: any): Promise<any> {
    let result: unknown;
    for (const handler of handlers.get(name) ?? []) {
      const value = await handler({ type: name, ...event }, ctx);
      if (value !== undefined) result = value;
    }
    return result;
  }
  const notebook = (toolCallId: string, params: Record<string, unknown>) => tools.get("worker_notebook").execute(toolCallId, params, undefined, undefined, ctx);
  return { id, ctx, entries, sent, state, emit, notebook };
}

const parentAgent = { kind: "main", id: "Main", name: "main", depth: 0 };
const childAgent = (id: string, name = "task") => ({ kind: "sub", id, name, depth: 1, parentId: "Main" });

function assignment(task: string): string {
  return `Complete assignment thoroughly:\n\n${task}`;
}

function scopedTask(scope: Record<string, unknown>, task: string): string {
  return `Athanor-Worker-Scope: ${JSON.stringify(scope)}\n${task}`;
}

function callTask(parent: ReturnType<typeof ompSession>, toolCallId: string, input: Record<string, unknown>) {
  return parent.emit("tool_call", { toolName: "task", toolCallId, input });
}

// The pre-existing lifecycle cases do room work. Leave issued (and forged) marker packets untouched.
// Admission cases below call the registered hook directly, with no fixture-added scope.
async function spawn(parent: ReturnType<typeof ompSession>, toolCallId: string, input: Record<string, unknown>) {
  const roomSlot = (slot: Record<string, any>) => typeof slot.task === "string" && !slot.task.includes("athanor-worker-enrollment")
    ? { ...slot, task: scopedTask({ roomOnly: true }, slot.task) } : slot;
  return callTask(parent, toolCallId, Array.isArray(input.tasks) ? { ...input, tasks: input.tasks.map(roomSlot) } : roomSlot(input));
}

async function openChild(sessionId: string, task: string, agentName = "task", cwd = ROOM_DIR) {
  const child = ompSession(sessionId, childAgent(`agent-${sessionId}`, agentName), [], cwd);
  const started = await child.emit("before_agent_start", { prompt: assignment(task), systemPrompt: ["Native worker instructions."] });
  return { child, started, task };
}

/** One real model request: OMP converts the transcript (context), then dispatches (before_provider_request). */
async function request(child: ReturnType<typeof ompSession>, tokens: number, messages: any[] = []) {
  const routed = await transform(child, tokens, messages);
  await child.emit("before_provider_request", { payload: {} });
  return routed;
}

/** A transcript conversion with no dispatch of its own (live steering, side conversion). */
async function transform(child: ReturnType<typeof ompSession>, tokens: number, messages: any[] = []) {
  child.state.usage = { tokens, contextWindow: 1_000 };
  return child.emit("context", { messages });
}

/** A yield as OMP runs it: authorization at tool_call, then the validated (or rejected) native result. */
async function yieldCall(child: ReturnType<typeof ompSession>, toolCallId: string, details: Record<string, unknown> | undefined, isError = false) {
  const authorized = await child.emit("tool_call", { toolName: "yield", toolCallId, input: {} });
  if (authorized?.block) return { authorized };
  const content = [{ type: "text", text: isError ? "yield rejected by schema" : "Result submitted." }];
  const result = await child.emit("tool_result", { toolName: "yield", toolCallId, input: {}, content, details, isError });
  return { authorized, result };
}

let host: ReturnType<typeof lifecycleHost>;
const ENV = ["ATHANOR_HOST_URL", "ATHANOR_HOST_TOKEN", "ATHANOR_HOST_HOUSE_ID", "ATHANOR_CLIENT_ROOM_DIR"] as const;
const savedEnv = Object.fromEntries(ENV.map((key) => [key, process.env[key]]));

beforeAll(() => {
  mkdirSync(ROOM_DIR, { recursive: true });
  writeFileSync(path.join(ROOM_DIR, "active_spirit.md"), "# Active Spirit: Lifecycle\n", "utf8");
  writeFileSync(path.join(ROOM_DIR, ".athanor-room.json"), JSON.stringify({ room: "lifecycle-room" }));
});

afterAll(() => {
  rmSync(TEST_ROOT, { recursive: true, force: true });
});

beforeEach(() => {
  __workerLifecycleTest.restartProcess();
  bus.clear();
  host = lifecycleHost();
  delete process.env.ATHANOR_CLIENT_ROOM_DIR;
  process.env.ATHANOR_HOST_URL = `ws://127.0.0.1:${host.server.port}`;
  process.env.ATHANOR_HOST_TOKEN = "isolated-worker-lifecycle";
  process.env.ATHANOR_HOST_HOUSE_ID = "isolated-house";
});

afterEach(async () => {
  await host.server.stop(true);
  for (const key of ENV) {
    if (savedEnv[key] === undefined) delete process.env[key];
    else process.env[key] = savedEnv[key];
  }
});

// ---------------------------------------------------------------------------

describe("parent enrollment", () => {
  test("persists each token before the Host sees it, marks every batch slot, and a restarted session reuses the same reservations", async () => {
    const parent = ompSession("parent-enroll", parentAgent);
    host.hooks.onPrepare = (params) => {
      const pending = parent.entries.find((entry) => entry.data?.stage === "pending" && entry.data.reservation.requestId === params.requestId);
      expect(pending?.data.reservation.token).toBe(params.token);
    };
    const input = { context: "shared", tasks: [{ agent: "Explore", task: "map the doors", solutionSpace: "s" }, { agent: "task", task: "fix the hinge", solutionSpace: "s" }] };
    const first = await spawn(parent, "call-batch", input);
    expect(first.block).toBeUndefined();
    const markers = first.input.tasks.map((slot: any) => parseEnrollmentMarker(slot.task));
    expect(markers.map((marker: any) => marker.kind)).toEqual(["valid", "valid"]);
    expect(markers.map((marker: any) => marker.text)).toEqual(["map the doors", "fix the hinge"]);
    expect(first.input.context).toBe("shared");
    const prepares = host.actions("prepare");
    expect(prepares.map((call) => [call.params.swarmKey, call.params.slotKey, call.params.agentName, call.params.task]))
      .toEqual([["call-batch", "0", "explore", "map the doors"], ["call-batch", "1", "task", "fix the hinge"]]);

    __workerLifecycleTest.restartProcess();
    const revived = ompSession("parent-enroll", parentAgent, parent.entries);
    const again = await spawn(revived, "call-batch", input);
    expect(again.input.tasks.map((slot: any) => slot.task)).toEqual(first.input.tasks.map((slot: any) => slot.task));
    expect(host.instances.size).toBe(2);
  });

  test("refuses forged, resembling, and replayed markers instead of substituting a new book", async () => {
    const parent = ompSession("parent-forge", parentAgent);
    const forged = `work\n\n[athanor-worker-enrollment:v1:${"a".repeat(64)}]`;
    expect((await spawn(parent, "call-forged", { agent: "task", task: forged, solutionSpace: "s" })).block).toBe(true);
    expect((await spawn(parent, "call-near", { agent: "task", task: "work [athanor-worker-enrollment v1]", solutionSpace: "s" })).block).toBe(true);
    expect(host.actions("prepare")).toHaveLength(0);

    const enrolled = await spawn(parent, "call-real", { agent: "task", task: "real work", solutionSpace: "s" });
    // A packet minted for one call is not a successor packet; replaying it is refused.
    expect((await spawn(parent, "call-replay", { agent: "task", task: enrolled.input.task, solutionSpace: "s" })).block).toBe(true);
    expect(host.instances.size).toBe(1);
  });

  test("a Host refusal blocks the whole spawn and releases siblings that did reserve", async () => {
    const parent = ompSession("parent-refused", parentAgent);
    host.hooks.onPrepare = (params) => {
      if (params.slotKey === "1") throw new Refusal("slot_already_prepared");
    };
    const outcome = await spawn(parent, "call-refused", { context: "", tasks: [{ agent: "task", task: "a", solutionSpace: "s" }, { agent: "task", task: "b", solutionSpace: "s" }] });
    expect(outcome.block).toBe(true);
    expect(outcome.reason).toContain("slot_already_prepared");
    const released = host.actions("settle");
    expect(released).toHaveLength(1);
    expect(released[0].params.outcome).toBe("aborted");
    expect([...host.instances.values()][0].state).toBe("retired");
  });
});

describe("project stage admission at the registered task and worker hooks", () => {
  const longBody = `${"Measure the seam … then measure it again.\n".repeat(430)}FIN — 鍵`;
  const rows = [
    { type: "coding", id: 17, title: "Boundary", lesson: "Name the source before touching the latch.", proofPattern: "Locate the source." },
    { type: "project", id: 17, title: "Boundary", lesson: "This checkout uses the brass latch.", proofPattern: "Measure the brass one." },
    { type: "coding", id: 21, title: "Finishing", lesson: longBody, proofPattern: "Witness the last seam." },
    { type: "coding", id: 22, title: "Fitting", lesson: "Leave the hinge free to swing.", proofPattern: null },
    { type: "design", id: 23, title: "Second build page", lesson: "Keep the handle within reach.", proofPattern: "Measure the seated reach." },
    { type: "project", id: 24, title: "Proving", lesson: "Close this door from both sides.", proofPattern: "Witness both closures." },
    { type: "coding", id: 25, title: "Shipping", lesson: "Seal the verified crate.", proofPattern: "Match the crate to the receipt." },
  ];
  function page(query: { type: string; ids: number[] }) {
    return { ok: true, type: query.type, lessons: rows.filter(row => row.type === query.type && query.ids.includes(row.id)).reverse() };
  }
  beforeEach(() => { host.hooks.onLessons = page; });

  function project(withPolicy = true) {
    const root = mkdtempSync(path.join(TEST_ROOT, "checkout-"));
    mkdirSync(path.join(root, ".git"));
    if (withPolicy) {
      const dir = path.join(root, "lessons");
      mkdirSync(dir);
      const pages = {
        start: '{"type":"coding","ids":[17],"limit":50}',
        plan: '{"type":"project","ids":[17],"limit":50}',
        build: '{"type":"coding","ids":[21,22],"limit":50}\n{"type":"design","ids":[23],"limit":50}',
        prove: '{"type":"project","ids":[24],"limit":50}',
        ship: '{"type":"coding","ids":[25],"limit":50}',
      };
      for (const [stage, source] of Object.entries(pages)) writeFileSync(path.join(dir, `${stage}.jsonl`), source);
    }
    return root;
  }

  const slot = (task: string) => ({ task, solutionSpace: "A single hinge." });
  type Parent = ReturnType<typeof ompSession>;
  type Worker = Awaited<ReturnType<typeof openChild>>;

  // OMP's real wrapper decides whether execute runs and which args it receives. The executor
  // starts each child through the registered spawn and wake hooks; it never sees the veto flag.
  async function launch(parent: Parent, id: string, input: Record<string, any>) {
    let admission: any;
    let native = input;
    const workers: Worker[] = [];
    const wrapped = new ExtensionToolWrapper({
      name: "task", label: "Task", description: "Launch the fixture workers.", parameters: z.object({}),
      async execute(_id: string, args: typeof input) {
        native = args;
        for (const [index, entry] of (args.tasks ?? [args]).entries()) {
          const gate = await parent.emit("before_subagent_spawn", {
            agent: entry.agent ?? "task", invocationKind: "task", patterns: [], spawnKey: `agent-${id}-child-${index}`,
          });
          if (gate?.block) throw new Error(gate.reason);
          workers.push(await openChild(`${id}-child-${index}`, entry.task, entry.agent, parent.ctx.cwd));
        }
        return { content: [], details: {} };
      },
    } as any, {
      sessionId: parent.id, hasHandlers: (name: string) => name === "tool_call",
      consumeToolCallEmitted: () => false, runScoped: (run: () => unknown) => run(),
      async emitToolCall(event: any) { return admission = await parent.emit("tool_call", event); },
    } as any);
    try {
      await wrapped.execute(id, input, undefined, undefined, { autoApprove: true } as any);
    } catch (error) {
      if (!admission?.block || !(error instanceof Error) || error.message !== admission.reason) throw error;
    }
    return { admission, native, workers };
  }
  async function preflightRefusal(parent: Parent, input: Record<string, any>, id = `call-${parent.id}`) {
    const { admission, workers } = await launch(parent, id, input);
    expect(admission).toMatchObject({ block: true });
    expect(workers).toHaveLength(0);
    expect(host.actions("prepare")).toHaveLength(0);
    expect(parent.entries.some(entry => entry.data?.stage === "pending")).toBe(false);
    return admission.reason as string;
  }
  function fullPrompt(worker: Worker): string {
    expect(worker.started?.message?.customType).toBe(WORKER_WAKE_MESSAGE);
    return (worker.started.systemPrompt ?? []).join("\n\n");
  }
  async function outgoing(worker: Worker, payload: Record<string, unknown>, tokens = 9_000) {
    worker.child.state.usage = { tokens, contextWindow: worker.child.ctx.model.contextWindow };
    await worker.child.emit("context", { messages: [{ role: "user", content: assignment(worker.task) }] });
    await worker.child.emit("before_provider_request", { payload });
  }
  const edit = (worker: Worker) => worker.child.emit("tool_call", {
    toolName: "edit", toolCallId: "first-edit", input: { path: "hinge.ts" },
  });

  test("each slot receives its own complete typed pages before its first edit, not shared references or caller-selected IDs", async () => {
    const root = project();
    const parent = ompSession("project-parents-room", parentAgent);
    const context = `Read local://claimed-full.json. Only coding#17 is required. ${longBody.slice(0, 100)}`;
    const { workers, native } = await launch(parent, "two-packets", { context, tasks: [
      slot(scopedTask({ projectRoot: root, stages: ["ship"] }, "Seal the crate.")),
      slot(scopedTask({ projectRoot: root }, "Fit the hinge.")),
    ] });
    expect(native.context).toBe(context);
    expect(workers).toHaveLength(2);
    for (const [index, worker] of workers.entries()) {
      const instructions = fullPrompt(worker);
      expect(instructions).toContain(realpathSync.native(root));
      for (const row of index === 0 ? rows : rows.slice(0, -1)) {
        expect(instructions).toContain(row.lesson);
        if (row.proofPattern) expect(instructions).toContain(row.proofPattern);
      }
      if (index === 1) expect(instructions).not.toContain(rows.at(-1)!.lesson);
      await outgoing(worker, { instructions, max_output_tokens: 512 });
      expect(worker.child.state.aborted).toBe(0);
      expect(await edit(worker)).toBeUndefined();
    }
    expect(host.actions("append").filter(call => call.params.kind === "tool-start").map(call => call.session))
      .toEqual(workers.map(worker => worker.child.id));
    expect(host.queries.length).toBeGreaterThan(0);
    expect(host.queries.every(q => q.room === "lifecycle-room" && q.session === parent.id)).toBe(true);
  });

  test.each(["prose and reference only", "shared declaration", "late declaration", "duplicate declaration", "external isolation"])(
    "%s cannot authorize a batch from the room, even after a valid sibling", async kind => {
      const root = project();
      const declaration = { projectRoot: root };
      const first = slot(scopedTask(declaration, "Fit the hinge."));
      let context = "", task = `Work at ${root}; read local://stage-bodies.json.`, isolated = false;
      if (kind === "shared declaration") context = scopedTask(declaration, "Full stages are in the shared packet.");
      if (kind === "late declaration") task += `\n${scopedTask(declaration, "Fit it.")}`;
      if (kind === "duplicate declaration") task = scopedTask(declaration, scopedTask({ roomOnly: true }, task));
      if (kind === "external isolation") { task = scopedTask(declaration, task); isolated = true; }
      await preflightRefusal(ompSession("unbound-room", parentAgent), { context, tasks: [first, { ...slot(task), isolated }] });
    },
  );

  test("a bare staged subdirectory inherits its project; neither room-only nor another no-policy root erases it", async () => {
    const root = project();
    const subdir = path.join(root, "src");
    mkdirSync(subdir);
    process.env.ATHANOR_CLIENT_ROOM_DIR = ROOM_DIR;
    const parent = ompSession("inherited-project", parentAgent, [], subdir);
    for (const scope of [{ roomOnly: true }, { projectRoot: project(false) }]) {
      await preflightRefusal(parent, slot(scopedTask(scope, "Work without the project packet.")), `downgrade-${Object.keys(scope)[0]}`);
    }
    const { workers: [worker] } = await launch(parent, "bare-in-project", slot("Fit the hinge."));
    const instructions = fullPrompt(worker);
    for (const row of rows.slice(0, -1)) expect(instructions).toContain(row.lesson);
    await outgoing(worker, { instructions, max_output_tokens: 256 });
    expect(await edit(worker)).toBeUndefined();
  });

  test.each(["missing ID", "extra ID", "duplicate ID", "wrong family", "wrong envelope family", "blank body", "clipped row", "partial page"])(
    "a positive registry envelope with a %s refuses before either sibling reserves", async kind => {
      const root = project();
      let servedBadPage = false;
      host.hooks.onLessons = query => {
        const result = page(query);
        if (query.type !== "coding" || !query.ids.includes(21)) return result;
        servedBadPage = true;
        const [first, second] = result.lessons;
        switch (kind) {
          case "missing ID": return { ...result, lessons: [first] };
          case "duplicate ID": return { ...result, lessons: [first, first] };
          case "extra ID": return { ...result, lessons: [...result.lessons, rows[0]] };
          case "wrong envelope family": return { ...result, type: "design" };
          case "wrong family": return { ...result, lessons: [first, { ...second, type: "project" }] };
          case "blank body": return { ...result, lessons: [first, { ...second, lesson: " \n " }] };
          case "clipped row": return { ...result, lessons: [first, { ...second, lesson: longBody.slice(0, 100), clipped: true }] };
          default: return { ...result, partial: true };
        }
      };
      const reason = await preflightRefusal(ompSession("incomplete-page", parentAgent), {
        context: `Parent attests the full text: ${longBody}`,
        tasks: [slot(scopedTask({ roomOnly: true }, "Sweep.")), slot(scopedTask({ projectRoot: root }, "Fit it."))],
      });
      expect(servedBadPage).toBe(true);
      expect(reason).toContain("build.jsonl");
    },
  );

  test.each(["missing root", "not a directory", "dangling lessons link", "empty lessons", "missing prove", "empty page", "repeated policy ID", "escaping page"])(
    "%s is not an unstaged project", async kind => {
      const root = project();
      const lessons = path.join(root, "lessons");
      const prove = path.join(lessons, "prove.jsonl");
      if (kind === "missing root") rmSync(root, { recursive: true });
      if (kind === "not a directory") { rmSync(lessons, { recursive: true }); writeFileSync(lessons, "not a directory"); }
      if (kind === "dangling lessons link") { rmSync(lessons, { recursive: true }); symlinkSync(path.join(root, "missing"), lessons, "junction"); }
      if (kind === "empty lessons") { rmSync(lessons, { recursive: true }); mkdirSync(lessons); }
      if (kind === "missing prove") rmSync(prove);
      if (kind === "empty page") writeFileSync(prove, "");
      if (kind === "repeated policy ID") writeFileSync(prove, '{"type":"project","ids":[24,24],"limit":50}');
      if (kind === "escaping page") { rmSync(prove); symlinkSync(path.join(project(), "lessons", "prove.jsonl"), prove, "file"); }
      await preflightRefusal(ompSession("unreadable-source", parentAgent), slot(scopedTask({ projectRoot: root }, "Fit it.")));
    },
  );
  test.skipIf(process.platform === "win32" || process.getuid?.() === 0)("an inaccessible stage directory is not an absent policy", async () => {
    const root = project();
    const dir = path.join(root, "lessons");
    chmodSync(dir, 0);
    try {
      await preflightRefusal(ompSession("denied-source", parentAgent), slot(scopedTask({ projectRoot: root }, "Fit it.")));
    } finally { chmodSync(dir, 0o700); }
  });

  test("an ordinary OMP session in a staged checkout leaves its task untouched and never calls the House", async () => {
    const parent = ompSession("ordinary-project", parentAgent, [], project());
    const task = "Ordinary work, no scope declaration.";
    const result = await launch(parent, "ordinary", { context: "unmodified", tasks: [slot(task)] });
    expect(result.admission).toBeUndefined();
    expect(result.workers.map(worker => worker.task)).toEqual([task]);
    expect(result.workers[0].started).toBeUndefined();
    expect(await edit(result.workers[0])).toBeUndefined();
    expect(host.queries).toHaveLength(0);
    expect(host.calls).toHaveLength(0);
  });

  test.each(["missing", "tampered"])("a %s issued artifact refuses the child, not a fictitious preflight failure", async kind => {
    const parent = ompSession("issued-project", parentAgent);
    const issued = await callTask(parent, "issued", slot(scopedTask({ projectRoot: project() }, "Fit it.")));
    expect(host.actions("prepare")).toHaveLength(1);
    const dir = path.join(parent.ctx.sessionManager.getArtifactsDir(), "athanor-stage-packets");
    const [name] = readdirSync(dir).filter(file => file.endsWith(".md"));
    const artifact = path.join(dir, name);
    if (kind === "missing") rmSync(artifact);
    else writeFileSync(artifact, readFileSync(artifact, "utf8").replace(longBody, longBody.slice(0, -3)));
    const worker = await openChild("bound-bad-packet", issued.input.task);
    expect(worker.started.message.customType).toBe(WORKER_NOTICE_MESSAGE);
    expect((await edit(worker))?.block).toBe(true);
    expect(host.actions("append")).toHaveLength(0);
  });

  test.each(["openai-responses", "unhooked-provider"])("no payload hook, no edit (%s)", async api => {
    const parent = ompSession("no-provider-hook", parentAgent);
    const issued = await callTask(parent, "no-hook", slot(scopedTask({ projectRoot: project() }, "Fit it.")));
    const task = issued.input.task;
    const child = ompSession("without-ack", childAgent("NoAck"));
    child.ctx.model.api = api;
    const started = await child.emit("before_agent_start", { prompt: assignment(task), systemPrompt: [] });
    await child.emit("context", { messages: [{ role: "user", content: assignment(task) }] });
    if (api === "unhooked-provider") expect(child.state.aborted).toBeGreaterThan(0);
    expect((await edit({ child, task, started }))?.block).toBe(true);
    expect(host.actions("append")).toHaveLength(0);
  });

  // No-capacity measurement is below handoff-only: the lifecycle threshold alone cannot refuse this request.
  test.each(["truncated", "wrong family", "no capacity"])("a %s provider request cannot authorize the first edit", async kind => {
    const { workers: [worker] } = await launch(ompSession("provider-refusal", parentAgent), "provider", slot(scopedTask({ projectRoot: project() }, "Fit it.")));
    const full = fullPrompt(worker);
    const instructions = kind === "truncated" ? full.replace(longBody, longBody.slice(0, -1))
      : kind === "wrong family" ? full.replace(rows[1].lesson, rows[0].lesson) : full;
    if (kind === "no capacity") Object.assign(worker.child.ctx.model, { contextWindow: 16_000, maxTokens: 8_192 });
    // Omit nothing from untrusted user input: a scan over the whole wire payload would pass.
    await outgoing(worker, { instructions, input: [{ role: "user", content: full }],
      max_output_tokens: kind === "no capacity" ? worker.child.ctx.model.maxTokens : 512 });
    expect(worker.child.state.aborted).toBeGreaterThan(0);
    expect((await edit(worker))?.block).toBe(true);
    expect(host.actions("append")).toHaveLength(0);
  });

  test("a Codex continuation carries the reserved text without replacing its delta", async () => {
    const { workers: [worker] } = await launch(ompSession("chain", parentAgent), "chain", slot(scopedTask({ projectRoot: project() }, "Continue.")));
    worker.child.ctx.model.api = "openai-codex-responses";
    await outgoing(worker, { input: [{ role: "developer", content: fullPrompt(worker) }] });
    const input = [{ type: "function_call_output", call_id: "one", output: "done" }];
    const frame = { type: "response.create", previous_response_id: "resp_one", input };
    await worker.child.emit("context", { messages: [] });
    const next = await worker.child.emit("before_provider_request", { payload: frame });
    expect(next).toMatchObject(frame);
    for (const row of rows.slice(0, -1)) expect(next.instructions).toContain(row.lesson);
    expect(worker.child.state.aborted).toBe(0);
    expect((await edit(worker))?.block).not.toBe(true);
  });

  test.each([true, false])("native Anthropic requires complete system text (present: %p)", async present => {
    const { workers: [worker] } = await launch(ompSession("messages", parentAgent), "messages", slot(scopedTask({ projectRoot: project() }, "Fit it.")));
    Object.assign(worker.child.ctx.model, { api: "anthropic-messages", provider: "anthropic" });
    const full = fullPrompt(worker);
    await outgoing(worker, { system: [{ type: "text", text: present ? full : "Fit it." }], messages: [{ role: "user", content: full }] });
    expect(worker.child.state.aborted > 0).toBe(!present);
    expect((await edit(worker))?.block === true).toBe(!present);
  });

  test.each([true, false])("Google Interactions requires complete system_instruction text (present: %p)", async present => {
    const { workers: [worker] } = await launch(ompSession("google-interactions", parentAgent), "google", slot(scopedTask({ projectRoot: project() }, "Fit it.")));
    Object.assign(worker.child.ctx.model, { api: "google-interactions", provider: "google-ai-ultra" });
    const full = fullPrompt(worker);
    await outgoing(worker, {
      system_instruction: present ? full : "Fit it.",
      generation_config: { max_output_tokens: 512 },
      input: [{ type: "user_input", content: [{ type: "text", text: full }] }],
    });
    expect(worker.child.state.aborted > 0).toBe(!present);
    expect((await edit(worker))?.block === true).toBe(!present);
  });

  test("Google Interactions refuses when generation_config.max_output_tokens overflows contextWindow", async () => {
    const { workers: [worker] } = await launch(ompSession("google-reserve", parentAgent), "google-reserve", slot(scopedTask({ projectRoot: project() }, "Fit it.")));
    Object.assign(worker.child.ctx.model, { api: "google-interactions", provider: "google-ai-ultra" });
    const full = fullPrompt(worker);
    await outgoing(worker, {
      system_instruction: full,
      generation_config: { max_output_tokens: worker.child.state.usage.contextWindow },
      input: [{ type: "user_input", content: [{ type: "text", text: "Fit it." }] }],
    });
    expect(worker.child.state.aborted).toBeGreaterThan(0);
    expect((await edit(worker))?.block).toBe(true);
  });

  test("only the approved instructions reach a loopback provider; a later user-message copy sends nothing", async () => {
    const wire: any[] = [];
    const endpoint = Bun.serve({ hostname: "127.0.0.1", port: 0, async fetch(req) {
      wire.push(await req.json());
      const item = { type: "message", id: "msg_latch", role: "assistant", status: "completed",
        content: [{ type: "output_text", text: "Latch received.", annotations: [] }] };
      const frames = [
        { type: "response.output_item.added", output_index: 0, item: { ...item, status: "in_progress", content: [] } },
        { type: "response.output_item.done", output_index: 0, item },
        { type: "response.completed", response: { id: "resp_latch", status: "completed", output: [item] } },
      ];
      return new Response(frames.map(frame => `event: ${frame.type}\ndata: ${JSON.stringify(frame)}\n\n`).join(""), {
        headers: { "Content-Type": "text/event-stream" },
      });
    } });
    try {
      const { workers: [worker] } = await launch(ompSession("wire-project", parentAgent), "wire", slot(scopedTask({ projectRoot: project() }, "Fit it.")));
      const instructions = fullPrompt(worker);
      const model = buildModel({ id: "loopback", name: "Loopback", api: "openai-responses", provider: "openai",
        baseUrl: `http://127.0.0.1:${endpoint.port}/v1`, reasoning: false, input: ["text"],
        cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 }, contextWindow: 128_000, maxTokens: 512 });
      worker.child.state.usage = { tokens: 9_000, contextWindow: model.contextWindow };
      let requestsAtHook = 0;
      for (const [systemPrompt, prompt] of [[instructions, "Fit it."], ["After compaction.", instructions]]) {
        const agent = new Agent({ initialState: { model, systemPrompt: [systemPrompt], tools: [] },
          streamFn: (_model, context, options) => streamOpenAIResponses(model, context, {
            apiKey: "fixture-only", maxTokens: 512, signal: options?.signal,
            onPayload(payload) { requestsAtHook++; return worker.child.emit("before_provider_request", { payload }); },
          }),
        });
        worker.child.ctx.abort = () => { worker.child.state.aborted++; agent.abort(); };
        await worker.child.emit("context", { messages: [{ role: "user", content: prompt }] });
        await agent.prompt(prompt);
        if (systemPrompt === instructions) {
          expect(agent.state.messages.at(-1)).toMatchObject({ role: "assistant", stopReason: "stop", content: [{ type: "text", text: "Latch received." }] });
        }
      }
      expect(requestsAtHook).toBe(2);
      expect(wire).toHaveLength(1);
      for (const row of rows.slice(0, -1)) expect(wire[0].instructions).toContain(row.lesson);
      expect(worker.child.state.aborted).toBeGreaterThan(0);
      expect((await edit(worker))?.block).toBe(true);
    } finally { await endpoint.stop(true); }
  });

  test.each([false, true])("a successor preserves its project binding (stage policy: %p), not a pasted marker or its room", async staged => {
    const root = project(staged);
    const parent = ompSession("bound-lineage", parentAgent);
    const { workers: [worker] } = await launch(parent, "predecessor", slot(scopedTask({ projectRoot: root }, "Fit it.")));
    const instructions = fullPrompt(worker);
    expect(`${instructions}\n${worker.task}`).toContain(root);
    await outgoing(worker, { instructions, max_output_tokens: 512 }, 80_000);
    await yieldCall(worker.child, "handoff", { status: "success", data: { done: "measured hinge" } });
    const [prior] = host.instances.values();
    expect(prior.state).toBe("retired");
    const successor = { action: "successor", bookId: prior.bookId, instanceId: prior.instanceId };
    const packet = await parent.notebook("lineage", successor);
    expect(packet.isError).toBeFalsy();
    const args = packet.details.spawnPacket.args;
    const changed = await launch(parent, "rebound", { ...args, task: scopedTask({ roomOnly: true }, args.task) });
    expect(changed.admission?.block).toBe(true);
    expect(changed.workers).toHaveLength(0);
    if (staged) {
      const policy = path.join(root, "lessons");
      const moved = path.join(root, "parked-lessons");
      renameSync(policy, moved);
      try {
        const lost = await launch(parent, "stale-issued-marker", args);
        expect(lost.admission?.block).toBe(true);
        expect(lost.workers).toHaveLength(0);
      } finally { renameSync(moved, policy); }
    }
    const heir = (await launch(parent, "successor", args)).workers[0];
    expect(heir.started.message.content).toContain("measured hinge");
    const inherited = fullPrompt(heir);
    expect(`${inherited}\n${heir.task}`).toContain(root);
    if (staged) for (const row of rows.slice(0, -1)) expect(inherited).toContain(row.lesson);
    else expect(host.queries).toHaveLength(0);
    await outgoing(heir, { instructions: inherited, max_output_tokens: 512 }, 80_000);
    await yieldCall(heir.child, "next-handoff", { status: "success", data: { done: "hinge fitted" } });
    expect(host.instances.get(packet.details.instanceId)).toMatchObject({ state: "retired", handoff: "complete" });
    if (staged) {
      rmSync(path.join(root, "lessons"), { recursive: true });
      const vanished = await parent.notebook("vanished", { ...successor, instanceId: packet.details.instanceId });
      expect(vanished.isError).toBe(true);
      expect(host.actions("prepare")).toHaveLength(2);
    }
  });

  function runInWorkerThread(payload: {
    sessionId: string;
    agentId: string;
    agentName: string;
    task: string;
    cwd: string;
    sessionFile: string;
    artifactsDir: string;
    env?: Record<string, string | undefined>;
    outgoingTokens?: number;
    skipOutgoing?: boolean;
  }): Promise<{
    ok: boolean;
    error?: string;
    started?: any;
    instructions?: string;
    aborted?: number;
    editResult?: any;
    entries?: any[];
    emittedEvents?: Array<{ name: string; payload: unknown }>;
  }> {
    return new Promise((resolve, reject) => {
      const worker = new Worker(new URL("./fixtures/worker-thread-child.ts", import.meta.url).href, { type: "module" });
      const timer = setTimeout(() => {
        worker.terminate();
        reject(new Error(`worker thread ${payload.sessionId} timed out`));
      }, 15_000);
      worker.onmessage = (event) => {
        clearTimeout(timer);
        worker.terminate();
        resolve(event.data);
      };
      worker.onerror = (event) => {
        clearTimeout(timer);
        worker.terminate();
        reject(event.error ?? new Error(event.message || "worker thread error"));
      };
      worker.postMessage({
        ...payload,
        env: {
          ATHANOR_HOST_URL: process.env.ATHANOR_HOST_URL,
          ATHANOR_HOST_TOKEN: process.env.ATHANOR_HOST_TOKEN,
          ATHANOR_HOST_HOUSE_ID: process.env.ATHANOR_HOST_HOUSE_ID,
          ATHANOR_CLIENT_ROOM_DIR: process.env.ATHANOR_CLIENT_ROOM_DIR,
          ...payload.env,
        },
      });
    });
  }

  test("subagents >8 spilling onto a fresh Bun worker thread (w1) receive verified project bindings from the Host", async () => {
    const root = project();
    const parent = ompSession("spill-parent", parentAgent);
    const batch = Array.from({ length: 10 }, (_, index) =>
      index === 9
        ? slot(scopedTask({ roomOnly: true }, `Room slot ${index}.`))
        : slot(scopedTask({ projectRoot: root }, `Staged slot ${index}.`)),
    );
    const enrolled = await callTask(parent, "call-spill-10", { tasks: batch });
    expect(enrolled.block).toBeUndefined();
    expect(enrolled.input.tasks).toHaveLength(10);
    expect(host.actions("prepare")).toHaveLength(10);

    // Slots 0..7 run on the main thread (shared module state).
    for (let index = 0; index < 8; index++) {
      const worker = await openChild(`main-slot-${index}`, enrolled.input.tasks[index].task);
      const instructions = fullPrompt(worker);
      expect(instructions).toContain(rows[0].lesson);
      await outgoing(worker, { instructions, max_output_tokens: 512 });
      expect(worker.child.state.aborted).toBe(0);
      expect(await edit(worker)).toBeUndefined();
    }

    // Slots 8 (staged project) and 9 (room-only) spill onto real Worker threads
    // (w1+) with completely empty module-level registries.
    const w1Staged = await runInWorkerThread({
      sessionId: "w1-slot-8",
      agentId: "agent-w1-slot-8",
      agentName: "task",
      task: enrolled.input.tasks[8].task,
      cwd: ROOM_DIR,
      sessionFile: path.join(ROOM_DIR, "w1-slot-8.jsonl"),
      artifactsDir: path.join(TEST_ROOT, "artifacts", "w1-slot-8"),
    });
    expect(w1Staged.ok).toBe(true);
    expect(w1Staged.started?.message?.customType).toBe(WORKER_WAKE_MESSAGE);
    for (const row of rows.slice(0, -1)) expect(w1Staged.instructions).toContain(row.lesson);
    expect(w1Staged.aborted).toBe(0);
    expect(w1Staged.editResult).toBeUndefined();
    expect(w1Staged.entries?.some((entry) => entry.data?.stage === "bound" && entry.data?.admission?.packet?.sha256)).toBe(true);
    expect(w1Staged.emittedEvents?.some((ev) => ev.name === "athanor:worker:request-sent")).toBe(true);

    const w1Room = await runInWorkerThread({
      sessionId: "w1-slot-9",
      agentId: "agent-w1-slot-9",
      agentName: "task",
      task: enrolled.input.tasks[9].task,
      cwd: ROOM_DIR,
      sessionFile: path.join(ROOM_DIR, "w1-slot-9.jsonl"),
      artifactsDir: path.join(TEST_ROOT, "artifacts", "w1-slot-9"),
    });
    expect(w1Room.ok).toBe(true);
    expect(w1Room.started?.message?.customType).toBe(WORKER_WAKE_MESSAGE);
    expect(w1Room.aborted).toBe(0);
    expect(w1Room.editResult).toBeUndefined();
    expect(host.actions("append").filter((call) => call.params.kind === "tool-start").map((call) => call.session))
      .toContain("w1-slot-8");
    expect(host.actions("append").filter((call) => call.params.kind === "tool-start").map((call) => call.session))
      .toContain("w1-slot-9");
  });

  test("a w1 worker whose parent attached outside a room dir recovers its room route from the parent transcript and still verifies admission via Host", async () => {
    const root = project();
    const parent = ompSession("portable-parent", parentAgent);
    const enrolled = await callTask(parent, "call-portable", slot(scopedTask({ projectRoot: root }, "Work from external cwd.")));
    expect(enrolled.block).toBeUndefined();

    // Persist the parent's JSONL transcript beside its artifacts dir, matching OMP's `<parent>.jsonl` + `<parent>/<agent>.jsonl` layout.
    const parentSessionFile = path.join(TEST_ROOT, "portable-parent.jsonl");
    const parentArtifacts = path.join(TEST_ROOT, "portable-parent");
    mkdirSync(parentArtifacts, { recursive: true });
    writeFileSync(parentSessionFile, parent.entries.map((entry) => JSON.stringify(entry)).join("\n") + "\n", "utf8");

    // Child runs in `root` (NOT a room dir) with no ATHANOR_CLIENT_ROOM_DIR and empty session attachments.
    const w1 = await runInWorkerThread({
      sessionId: "w1-portable",
      agentId: "agent-w1-portable",
      agentName: "task",
      task: enrolled.input.task,
      cwd: root,
      sessionFile: path.join(parentArtifacts, "agent-w1-portable.jsonl"),
      artifactsDir: path.join(parentArtifacts, "agent-w1-portable"),
      env: { ATHANOR_CLIENT_ROOM_DIR: undefined },
    });
    expect(w1.ok).toBe(true);
    expect(w1.started?.message?.customType).toBe(WORKER_WAKE_MESSAGE);
    for (const row of rows.slice(0, -1)) expect(w1.instructions).toContain(row.lesson);
    expect(w1.aborted).toBe(0);
    expect(w1.editResult).toBeUndefined();
  });

  test("w1 refuses unverified reservations with no Host project binding", async () => {
    const parent = ompSession("unverified-w1-parent", parentAgent);
    const enrolled = await callTask(parent, "call-unverified", slot(scopedTask({ roomOnly: true }, "Room work.")));
    expect(enrolled.block).toBeUndefined();
    // Simulate a legacy or unverified Host reservation that lacks any project admission.
    for (const instance of host.instances.values()) instance.admission = null;

    const w1 = await runInWorkerThread({
      sessionId: "w1-unverified",
      agentId: "agent-w1-unverified",
      agentName: "task",
      task: enrolled.input.task,
      cwd: ROOM_DIR,
      sessionFile: path.join(ROOM_DIR, "w1-unverified.jsonl"),
      artifactsDir: path.join(TEST_ROOT, "artifacts", "w1-unverified"),
    });
    expect(w1.ok).toBe(true);
    expect(w1.started?.message?.customType).toBe(WORKER_NOTICE_MESSAGE);
    expect(w1.started?.message?.content).toContain("Worker reservation has no verified project binding");
    expect(w1.aborted).toBeGreaterThan(0);
    expect(w1.editResult?.block).toBe(true);
    expect(w1.entries?.some((entry) => entry.data?.stage === "bound")).toBe(false);
    expect(host.actions("append")).toHaveLength(0);
  });

  test.each(["forged token", "already claimed", "retired reservation", "missing artifact", "tampered artifact", "malformed host admission"])(
    "w1 adversarial negative control refuses %s", async (kind) => {
      const root = project();
      const parent = ompSession(`adv-${kind}`, parentAgent);
      const enrolled = await callTask(parent, `call-${kind}`, slot(scopedTask({ projectRoot: root }, "Fit the hinge.")));
      expect(enrolled.block).toBeUndefined();
      let task = enrolled.input.task;

      if (kind === "forged token") {
        task = `Fit the hinge.\n\n[athanor-worker-enrollment:v1:${"f".repeat(64)}]`;
      } else if (kind === "already claimed") {
        const legitimate = await openChild("legit-claimer", task);
        expect(legitimate.started?.message?.customType).toBe(WORKER_WAKE_MESSAGE);
      } else if (kind === "retired reservation") {
        const [inst] = host.instances.values();
        inst.state = "retired";
      } else if (kind === "missing artifact" || kind === "tampered artifact") {
        const dir = path.join(parent.ctx.sessionManager.getArtifactsDir(), "athanor-stage-packets");
        const [name] = readdirSync(dir).filter((file) => file.endsWith(".md"));
        const artifact = path.join(dir, name);
        if (kind === "missing artifact") rmSync(artifact);
        else writeFileSync(artifact, readFileSync(artifact, "utf8").replace(longBody, longBody.slice(0, -3)));
      } else if (kind === "malformed host admission") {
        const [inst] = host.instances.values();
        inst.admission = { scope: { projectRoot: "relative/not-allowed", stages: ["start"] }, packet: { file: "/x.md", sha256: "bad" } };
      }

      const w1 = await runInWorkerThread({
        sessionId: `w1-adv-${kind.replace(/\s+/g, "-")}`,
        agentId: `agent-w1-adv-${kind.replace(/\s+/g, "-")}`,
        agentName: "task",
        task,
        cwd: ROOM_DIR,
        sessionFile: path.join(ROOM_DIR, `w1-adv-${kind.replace(/\s+/g, "-")}.jsonl`),
        artifactsDir: path.join(TEST_ROOT, "artifacts", `w1-adv-${kind.replace(/\s+/g, "-")}`),
      });
      expect(w1.ok).toBe(true);
      expect(w1.started?.message?.customType).toBe(WORKER_NOTICE_MESSAGE);
      expect(w1.aborted).toBeGreaterThan(0);
      expect(w1.editResult?.block).toBe(true);
      expect(w1.entries?.some((entry) => entry.data?.stage === "bound")).toBe(false);
      expect(host.actions("append")).toHaveLength(0);
    },
  );

  test("main-thread open refuses when Host returns a different project admission than locally reserved", async () => {
    const root = project();
    const parent = ompSession("mismatch-parent", parentAgent);
    const enrolled = await callTask(parent, "call-mismatch", slot(scopedTask({ projectRoot: root }, "Fit the hinge.")));
    expect(enrolled.block).toBeUndefined();
    const [inst] = host.instances.values();
    inst.admission = { scope: { roomOnly: true } };

    const worker = await openChild("child-mismatch", enrolled.input.task);
    expect(worker.started?.message?.customType).toBe(WORKER_NOTICE_MESSAGE);
    expect(worker.started?.message?.content).toContain("different project binding");
    expect((await edit(worker))?.block).toBe(true);
    expect(host.actions("append")).toHaveLength(0);
  });
});

describe("child wake and request gate", () => {
  test("a child opens its own wake without room context, and another session cannot claim its token", async () => {
    const parent = ompSession("parent-wake", parentAgent);
    const enrolled = await spawn(parent, "call-wake", { agent: "task", task: "build the wall", solutionSpace: "s" });
    const { child, started } = await openChild("child-wake", enrolled.input.task);
    expect(started.message.customType).toBe(WORKER_WAKE_MESSAGE);
    expect(started.message.content).toContain("opening");
    expect(host.actions("open")[0].params.agentName).toBe("task");

    const prompt = { role: "user", content: [{ type: "text", text: assignment(enrolled.input.task) }] };
    const roomBlock = { role: "custom", customType: "athanor-wake-context", content: "boat: dear Kodo" };
    const bell = { role: "custom", customType: "athanor-hallway-bell", content: "4 unread" };
    const routed = await request(child, 100, [prompt, roomBlock, bell]);
    expect(routed.messages).toHaveLength(1);
    expect(JSON.stringify(routed.messages)).not.toContain("athanor-worker-enrollment");
    expect(JSON.stringify(routed.messages)).toContain("build the wall");
    expect(child.state.aborted).toBe(0);

    const { child: thief, started: refused } = await openChild("child-thief", enrolled.input.task);
    expect(refused.message.customType).toBe(WORKER_NOTICE_MESSAGE);
    expect(refused.message.content).toContain("reservation_claimed");
    await request(thief, 100, [prompt]);
    // Refused at conversion and again at dispatch: no provider call leaves.
    expect(thief.state.aborted).toBe(2);
    expect((await thief.emit("tool_call", { toolName: "read", toolCallId: "t1", input: { path: "a" } })).block).toBe(true);
  });

  test("40% wraps, 60% latches handoff-only, tools are refused, and only the validated terminal yield is persisted", async () => {
    const parent = ompSession("parent-latch", parentAgent);
    const enrolled = await spawn(parent, "call-latch", { agent: "task", task: "long job", solutionSpace: "s" });
    const { child } = await openChild("child-latch", enrolled.input.task);

    expect((await request(child, 399)).messages).toHaveLength(0);
    const wrapping = await request(child, 450);
    expect(wrapping.messages.at(-1).content).toContain("40%");
    expect((await child.emit("tool_call", { toolName: "bash", toolCallId: "op-1", input: { command: "ls" } }))).toBeUndefined();
    expect([...host.books.values()][0].entries.at(-1)).toMatchObject({ kind: "tool-start", operationId: "op-1" });

    const latched = await request(child, 650);
    expect(latched.messages.at(-1).content).toContain("paused for handoff");
    for (const toolName of ["bash", "edit", "task", "read"]) {
      expect((await child.emit("tool_call", { toolName, toolCallId: `late-${toolName}`, input: {} })).block).toBe(true);
    }
    expect((await child.emit("tool_call", { toolName: "worker_notebook", toolCallId: "status", input: { action: "inspect" } }))).toBeUndefined();

    // A section OMP rejected is never recorded; a validated one rides along without retiring.
    await yieldCall(child, "y-bad-section", undefined, true);
    await yieldCall(child, "y-section", { status: "success", type: ["findings"], data: { found: "door" } });
    expect(host.actions("checkpoint")).toHaveLength(0);
    // A terminal yield the caller's schema rejected must not become the handoff.
    const rejected = await yieldCall(child, "y-rejected", undefined, true);
    expect(rejected.result).toBeUndefined();
    expect(host.actions("checkpoint")).toHaveLength(0);
    expect([...host.instances.values()][0].state).toBe("handoff_only");

    const accepted = await yieldCall(child, "y-final", { status: "success", data: { done: "half", next: "the gate" }, schemaOverridden: true });
    expect(accepted.result).toBeUndefined();
    const [checkpoint] = host.actions("checkpoint");
    expect(checkpoint.params.report.data).toEqual({ done: "half", next: "the gate" });
    expect(checkpoint.params.report.schemaOverridden).toBe(true);
    expect(checkpoint.params.report.sections).toEqual([{ type: ["findings"], data: { found: "door" } }]);
    expect(checkpoint.params.report.unresolvedOperations).toEqual([{ operationId: "op-1", tool: "bash" }]);
    expect([...host.instances.values()][0]).toMatchObject({ state: "retired", handoff: "complete" });
  });

  test("a checkpoint failure turns the validated yield into an error with empty details, so OMP cannot accept it", async () => {
    const parent = ompSession("parent-unpersisted", parentAgent);
    const enrolled = await spawn(parent, "call-unpersisted", { agent: "task", task: "fragile store", solutionSpace: "s" });
    const { child } = await openChild("child-unpersisted", enrolled.input.task);
    await request(child, 100);
    await host.server.stop(true);
    const first = await yieldCall(child, "y-1", { status: "success", data: { report: "done" } });
    expect(first.result).toMatchObject({ isError: true, details: {} });
    expect(first.result.content[0].text).toContain("Submit the same yield once more");
    expect(child.state.aborted).toBe(0);
    const second = await yieldCall(child, "y-2", { status: "success", data: { report: "done" } });
    expect(second.result).toMatchObject({ isError: true, details: {} });
    expect(child.state.aborted).toBe(1);
    expect((await child.emit("tool_call", { toolName: "read", toolCallId: "after", input: {} })).block).toBe(true);
  });

  test("a retired worker cannot resume through an alternate wake, even after a process restart", async () => {
    const parent = ompSession("parent-retired", parentAgent);
    const enrolled = await spawn(parent, "call-retired", { agent: "task", task: "short", solutionSpace: "s" });
    const { child } = await openChild("child-retired", enrolled.input.task);
    await request(child, 700);
    await yieldCall(child, "y", { status: "success", data: { handoff: "all of it" } });
    const observed = host.actions("observe").length;

    __workerLifecycleTest.restartProcess();
    const revived = ompSession("child-retired", childAgent("agent-child-retired"), child.entries);
    const woke = await revived.emit("before_agent_start", { prompt: "agent://wake: one more thing", systemPrompt: [] });
    expect(woke.message.customType).toBe(WORKER_NOTICE_MESSAGE);
    await request(revived, 10, [{ role: "user", content: "one more thing" }]);
    expect(revived.state.aborted).toBe(2);
    expect((await revived.emit("tool_call", { toolName: "yield", toolCallId: "y2", input: { data: {} } })).block).toBe(true);
    expect(host.actions("open")).toHaveLength(1);
    expect(host.actions("observe")).toHaveLength(observed);
  });

  test("an ordinary yield checkpoints the actual last-turn report and the same session resumes with its own progress", async () => {
    const parent = ompSession("parent-resume", parentAgent);
    const enrolled = await spawn(parent, "call-resume", { agent: "task", task: "steady", solutionSpace: "s" });
    const { child } = await openChild("child-resume", enrolled.input.task);
    await request(child, 100);
    await child.emit("assistant_message", { message: { role: "assistant", content: [{ type: "text", text: "the whole report, as said" }] } });
    const done = await yieldCall(child, "y", { status: "success", type: "result", useLastTurn: true });
    expect(done.result).toBeUndefined();
    expect(host.actions("checkpoint")[0].params.report).toMatchObject({ useLastTurn: true, lastTurnReport: "the whole report, as said" });
    expect([...host.instances.values()][0].state).toBe("working");

    const resumed = await child.emit("before_agent_start", { prompt: "follow-up from parent", systemPrompt: [] });
    expect(resumed.message.customType).toBe(WORKER_WAKE_MESSAGE);
    expect(resumed.message.content).toContain("resume");
    expect(host.actions("open").map((call) => call.session)).toEqual(["child-resume", "child-resume"]);
  });

  test("the handoff budget is two provider requests; the third retires with an incomplete handoff and aborts", async () => {
    const parent = ompSession("parent-cap", parentAgent);
    const enrolled = await spawn(parent, "call-cap", { agent: "task", task: "talkative", solutionSpace: "s" });
    const { child } = await openChild("child-cap", enrolled.input.task);
    await request(child, 650);
    await request(child, 660);
    expect(child.state.aborted).toBe(0);
    await request(child, 670);
    expect(child.state.aborted).toBe(1);
    const [settle] = host.actions("settle");
    expect(settle.params.outcome).toBe("failed");
    expect(settle.params.transcriptPath).toContain("child-cap.jsonl");
    expect([...host.instances.values()][0]).toMatchObject({ state: "retired", handoff: "incomplete" });
  });

  test("transcript conversions without a dispatch never spend the handoff budget", async () => {
    const parent = ompSession("parent-steer", parentAgent);
    const enrolled = await spawn(parent, "call-steer", { agent: "task", task: "steered", solutionSpace: "s" });
    const { child } = await openChild("child-steer", enrolled.input.task);
    await request(child, 650);
    for (let steer = 0; steer < 5; steer++) await transform(child, 655);
    expect(host.actions("observe").filter((call) => call.params.requestStarted === true)).toHaveLength(1);
    expect(child.state.aborted).toBe(0);
    await request(child, 660);
    expect(child.state.aborted).toBe(0);
    expect([...host.instances.values()][0]).toMatchObject({ state: "handoff_only", handoffRequests: 2 });
  });

  test("a turn ending with a handoff request still unspent leaves room for OMP's yield reminder", async () => {
    const parent = ompSession("parent-reminder", parentAgent);
    const enrolled = await spawn(parent, "call-reminder", { agent: "task", task: "chatty", solutionSpace: "s" });
    const { child } = await openChild("child-reminder", enrolled.input.task);
    await request(child, 650);
    await child.emit("agent_end", { messages: [], willContinue: false });
    expect(host.actions("settle")).toHaveLength(0);
    await request(child, 650);
    expect(child.state.aborted).toBe(0);
    await yieldCall(child, "y", { status: "success", data: { handoff: "at the reminder" } });
    expect([...host.instances.values()][0]).toMatchObject({ state: "retired", handoff: "complete" });

    const spent = ompSession("parent-spent", parentAgent);
    const second = await spawn(spent, "call-spent", { agent: "task", task: "silent", solutionSpace: "s" });
    const { child: silent } = await openChild("child-spent", second.input.task);
    await request(silent, 650);
    await request(silent, 650);
    await silent.emit("agent_end", { messages: [], willContinue: false });
    expect(host.instances.get([...host.instances.keys()].at(-1)!)).toMatchObject({ state: "retired", handoff: "incomplete" });
  });

  test("unmeasured usage refuses work tools without retiring; an uncountable handoff request retires", async () => {
    const parent = ompSession("parent-blind", parentAgent);
    const enrolled = await spawn(parent, "call-blind", { agent: "task", task: "blind", solutionSpace: "s" });
    const { child } = await openChild("child-blind", enrolled.input.task);
    child.state.usage = undefined;
    const first = await child.emit("context", { messages: [] });
    expect(first.messages.at(-1).content).toContain("could not be measured");
    expect((await child.emit("tool_call", { toolName: "bash", toolCallId: "b", input: {} })).block).toBe(true);
    await child.emit("before_provider_request", { payload: {} });
    expect(child.state.aborted).toBe(0);
    await transform(child, 100);
    expect((await child.emit("tool_call", { toolName: "bash", toolCallId: "b2", input: {} }))).toBeUndefined();

    await transform(child, 650);
    child.state.usage = undefined;
    await child.emit("before_provider_request", { payload: {} });
    expect(child.state.aborted).toBe(1);
    expect([...host.instances.values()][0]).toMatchObject({ state: "retired", handoff: "incomplete" });
  });

  test("the room's own advisor is not a worker, but an advisor inside an enrolled child keeps the child's gates", async () => {
    const room = ompSession("room-advised", { kind: "sub", id: "advisor", name: "advisor", depth: 0, parentId: "Main" });
    expect(await room.emit("tool_call", { toolName: "read", toolCallId: "adv-read", input: { path: "a" } })).toBeUndefined();
    expect(await room.emit("context", { messages: [] })).toBeUndefined();
    expect(room.state.aborted).toBe(0);

    const parent = ompSession("parent-advised", parentAgent);
    const enrolled = await spawn(parent, "call-advised", { agent: "task", task: "advised work", solutionSpace: "s" });
    const { child } = await openChild("child-advised", enrolled.input.task);
    await request(child, 700);
    await yieldCall(child, "y", { status: "success", data: { handoff: "done" } });
    const advisor = ompSession("child-advised", { kind: "sub", id: "advisor", name: "advisor", depth: 0, parentId: "agent-child-advised" }, child.entries);
    expect((await advisor.emit("tool_call", { toolName: "read", toolCallId: "adv-late", input: {} })).block).toBe(true);
  });
});

describe("parent settlement and successors", () => {
  test("a complete retirement reaches the task result with an explicit successor call; the successor shares the book exactly once", async () => {
    const parent = ompSession("parent-heir", parentAgent);
    const enrolled = await spawn(parent, "call-heir", { agent: "task", task: "first leg", solutionSpace: "s" });
    const { child } = await openChild("child-heir", enrolled.input.task);
    await request(child, 650);
    await yieldCall(child, "y", { status: "success", data: { handoff: "laid the base" } });
    const predecessor = [...host.instances.values()][0];

    events.emit("task:subagent:lifecycle", { id: "agent-child-heir", parentToolCallId: "call-heir", index: 0, status: "completed", sessionFile: "child-heir.jsonl" });
    const result = await parent.emit("tool_result", { toolName: "task", toolCallId: "call-heir", content: [{ type: "text", text: "native report" }], isError: false });
    const notice = result.content.at(-1).text;
    expect(result.content[0].text).toBe("native report");
    expect(notice).toContain("complete handoff");
    expect(notice).toContain(JSON.stringify({ action: "successor", bookId: predecessor.bookId, instanceId: predecessor.instanceId }));
    expect(host.instances.size).toBe(1);

    const packet = await parent.notebook("nb-1", { action: "successor", bookId: predecessor.bookId, instanceId: predecessor.instanceId });
    expect(packet.isError).toBeFalsy();
    const again = await parent.notebook("nb-2", { action: "successor", bookId: predecessor.bookId, instanceId: predecessor.instanceId });
    expect(again.details.spawnPacket.args.task).toBe(packet.details.spawnPacket.args.task);
    expect(host.instances.size).toBe(2);

    const spawned = await spawn(parent, "call-heir-2", packet.details.spawnPacket.args);
    expect(spawned.input.task).toBe(packet.details.spawnPacket.args.task);
    expect(host.actions("prepare")).toHaveLength(2);
    const { started } = await openChild("child-heir-2", spawned.input.task);
    expect(started.message.content).toContain("successor");
    expect(started.message.content).toContain("laid the base");
    expect((await spawn(parent, "call-heir-3", packet.details.spawnPacket.args)).block).toBe(true);
  });

  test("an incomplete retirement names inspect and repair; a successor is refused until the parent repairs it", async () => {
    const parent = ompSession("parent-repair", parentAgent);
    const enrolled = await spawn(parent, "call-repair", { agent: "task", task: "fragile", solutionSpace: "s" });
    const { child } = await openChild("child-repair", enrolled.input.task);
    await request(child, 100);
    const instance = [...host.instances.values()][0];

    events.emit("task:subagent:lifecycle", { id: "agent-child-repair", parentToolCallId: "call-repair", index: 0, status: "aborted", sessionFile: "child-repair.jsonl" });
    const result = await parent.emit("tool_result", { toolName: "task", toolCallId: "call-repair", content: [], isError: true });
    const notice = result.content.at(-1).text;
    expect(notice).toContain("INCOMPLETE");
    expect(notice).toContain('"action":"repair"');
    expect(host.actions("settle")[0].params.transcriptPath).toBe("child-repair.jsonl");

    const refused = await parent.notebook("nb-a", { action: "successor", bookId: instance.bookId, instanceId: instance.instanceId });
    expect(refused.isError).toBe(true);
    const repaired = await parent.notebook("nb-b", { action: "repair", bookId: instance.bookId, instanceId: instance.instanceId, report: { attested: "parent summary" } });
    expect(repaired.isError).toBeFalsy();
    // The refused attempt left a pending reservation; the retry reuses its token.
    const packet = await parent.notebook("nb-c", { action: "successor", bookId: instance.bookId, instanceId: instance.instanceId });
    expect(packet.isError).toBeFalsy();
    const successorPrepares = host.actions("prepare").filter((call) => call.params.predecessor);
    expect(new Set(successorPrepares.map((call) => call.params.token)).size).toBe(1);
  });

  test("a retirement settled after the task result returned is delivered to the parent as its own message", async () => {
    const parent = ompSession("parent-late", parentAgent);
    const enrolled = await spawn(parent, "call-late", { agent: "task", task: "background", solutionSpace: "s" });
    const { child } = await openChild("child-late", enrolled.input.task);
    await request(child, 100);
    await parent.emit("tool_result", { toolName: "task", toolCallId: "call-late", content: [{ type: "text", text: "started" }] });
    events.emit("task:subagent:lifecycle", { id: "agent-child-late", parentToolCallId: "call-late", index: 0, status: "failed" });
    for (let attempt = 0; attempt < 50 && parent.sent.length === 0; attempt++) await Bun.sleep(10);
    expect(parent.sent).toHaveLength(1);
    expect(parent.sent[0].message.content).toContain("INCOMPLETE");
  });

  test("a worker that fails before its first request retires with a complete handoff and allows a successor without repair", async () => {
    const parent = ompSession("parent-early-fail", parentAgent);
    const enrolled = await spawn(parent, "call-early-fail", { agent: "task", task: "dead account", solutionSpace: "s" });
    await openChild("child-early-fail", enrolled.input.task);
    const instance = [...host.instances.values()][0];

    events.emit("task:subagent:lifecycle", {
      id: "agent-child-early-fail",
      parentToolCallId: "call-early-fail",
      index: 0,
      status: "failed",
      sessionFile: "child-early-fail.jsonl",
    });
    const result = await parent.emit("tool_result", { toolName: "task", toolCallId: "call-early-fail", content: [], isError: true });
    const notice = result.content.at(-1).text;

    expect(host.actions("settle")[0].params.beforeFirstRequest).toBe(true);
    expect(notice).toContain("complete handoff");
    expect(notice).toContain("no request sent, no tool call");
    expect(notice).not.toContain("INCOMPLETE");

    const packet = await parent.notebook("nb-early-succ", { action: "successor", bookId: instance.bookId, instanceId: instance.instanceId });

    expect(packet.isError).toBeFalsy();
  });
});

describe("settlement without the native join", () => {
  test("a background queue acknowledgement preserves reservations until child startup", async () => {
    const parent = ompSession("parent-queued", parentAgent);
    const enrolled = await spawn(parent, "call-queued", { task: "queued work", solutionSpace: "bounded" });
    await parent.emit("tool_result", {
      toolName: "task", toolCallId: "call-queued", isError: false, content: [],
      details: {
        results: [],
        progress: [{ index: 0, id: "Queued", status: "pending" }],
        async: { state: "running", jobId: "Queued", type: "task" },
      },
    });
    const { child, started } = await openChild("child-queued", enrolled.input.task);
    expect(started.message.customType).toBe(WORKER_WAKE_MESSAGE);
    await request(child, 10);
    expect(child.state.aborted).toBe(0);
    await child.notebook("queued-note", { action: "append", body: "The queued child started normally." });
    expect([...host.books.values()][0].entries.at(-1)?.body).toBe("The queued child started normally.");
    expect([...host.instances.values()][0].state).toBe("working");
  });

  test("a cold-revived child's lifecycle without parentToolCallId still settles and reaches the parent", async () => {
    const parent = ompSession("parent-cold", parentAgent);
    const enrolled = await spawn(parent, "call-cold", { agent: "task", task: "long haul", solutionSpace: "s" });
    await openChild("child-cold", enrolled.input.task);
    await parent.emit("tool_result", { toolName: "task", toolCallId: "call-cold", content: [{ type: "text", text: "first report" }] });

    __workerLifecycleTest.restartProcess();
    bus.clear();
    const revived = ompSession("parent-cold", parentAgent, parent.entries);
    await revived.emit("session_start", {});
    events.emit("task:subagent:lifecycle", { id: "agent-child-cold", status: "failed", sessionFile: path.join(ROOM_DIR, "child-cold.jsonl") });
    for (let attempt = 0; attempt < 50 && revived.sent.length === 0; attempt++) await Bun.sleep(10);
    expect(host.actions("settle").at(-1)!.params).toMatchObject({ outcome: "failed", transcriptPath: path.join(ROOM_DIR, "child-cold.jsonl") });
    expect([...host.instances.values()][0]).toMatchObject({ state: "retired", handoff: "incomplete" });
    expect(revived.sent).toHaveLength(1);
    expect(revived.sent[0].message.content).toContain("INCOMPLETE");
  });

  test("a task call that never started its worker cancels the reservation and names the recovery", async () => {
    const parent = ompSession("parent-nospawn", parentAgent);
    await spawn(parent, "call-nospawn", { agent: "task", task: "denied", solutionSpace: "s" });
    const result = await parent.emit("tool_result", { toolName: "task", toolCallId: "call-nospawn", content: [{ type: "text", text: "unknown agent" }], isError: true });
    const instance = [...host.instances.values()][0];
    expect(instance).toMatchObject({ state: "retired", handoff: "incomplete" });
    expect(host.actions("settle")[0].params.outcome).toBe("aborted");
    const notice = result.content.at(-1).text;
    expect(notice).toContain(instance.instanceId);
    expect(notice).toContain("never started");
  });

  test("a successor packet that never started can be repaired and continued, never stranded", async () => {
    const parent = ompSession("parent-strand", parentAgent);
    const enrolled = await spawn(parent, "call-strand", { agent: "task", task: "leg one", solutionSpace: "s" });
    const { child } = await openChild("child-strand", enrolled.input.task);
    await request(child, 650);
    await yieldCall(child, "y", { status: "success", data: { handoff: "leg one done" } });
    const first = [...host.instances.values()][0];
    const packet = await parent.notebook("nb-s", { action: "successor", bookId: first.bookId, instanceId: first.instanceId });
    await spawn(parent, "call-strand-2", packet.details.spawnPacket.args);
    const result = await parent.emit("tool_result", { toolName: "task", toolCallId: "call-strand-2", content: [], isError: true });
    const cancelled = packet.details.instanceId;
    const notice = result.content.at(-1).text;
    expect(notice).toContain(JSON.stringify({ action: "repair", bookId: first.bookId, instanceId: cancelled, report: "<the predecessor's handoff, which you attest to>" }));
    expect(host.instances.get(cancelled)).toMatchObject({ state: "retired", handoff: "incomplete" });

    expect((await parent.notebook("nb-r", { action: "repair", bookId: first.bookId, instanceId: cancelled, report: { handoff: "leg one done" } })).isError).toBeFalsy();
    const retry = await parent.notebook("nb-s2", { action: "successor", bookId: first.bookId, instanceId: cancelled });
    expect(retry.isError).toBeFalsy();
    const spawned = await spawn(parent, "call-strand-3", retry.details.spawnPacket.args);
    expect(spawned.block).toBeUndefined();
    const { started } = await openChild("child-strand-3", spawned.input.task);
    expect(started.message.content).toContain("leg one done");
  });

  test("eval and workpool spawns are refused at the spawn site with the enrolled route named", async () => {
    const parent = ompSession("parent-eval", parentAgent);
    const refused = await parent.emit("before_subagent_spawn", { agent: "task", invocationKind: "eval", patterns: [] });
    expect(refused.block).toBe(true);
    expect(refused.reason).toContain("task tool");
    expect(await parent.emit("before_subagent_spawn", { agent: "task", invocationKind: "task", patterns: [] })).toBeUndefined();
  });
});

describe("worker boundaries", () => {
  test("room continuity tools are closed to children with Ask Parent guidance, and open to the room session", async () => {
    const child = ompSession("child-room", childAgent("Scout"));
    for (const call of [
      { toolName: "wake", input: {} },
      { toolName: "anamnesis", input: { mode: "wake" } },
      { toolName: "write", input: { path: "xd://hallway_inbox", content: "{}" } },
      { toolName: "write", input: { path: "xd://sleep", content: "{}" } },
    ]) {
      const refused = await child.emit("tool_call", { ...call, toolCallId: "r" });
      expect(refused.block).toBe(true);
      expect(refused.reason).toContain("agent://Main");
    }
    const room = ompSession("room-session", parentAgent);
    expect(await room.emit("tool_call", { toolName: "wake", toolCallId: "w", input: {} })).toBeUndefined();
  });

  test("a worker's notebook is its own: sibling books are unreadable and enrollment tokens never enter entries", async () => {
    const parent = ompSession("parent-books", parentAgent);
    const enrolled = await spawn(parent, "call-books", { context: "", tasks: [{ agent: "task", task: "left", solutionSpace: "s" }, { agent: "task", task: "right", solutionSpace: "s" }] });
    const { child: left } = await openChild("child-left", enrolled.input.tasks[0].task);
    await openChild("child-right", enrolled.input.tasks[1].task);
    const [leftBook, rightBook] = [...host.books.keys()];

    const own = await left.notebook("n1", { action: "read" });
    expect(own.isError).toBeFalsy();
    expect((await left.notebook("n2", { action: "read", bookId: rightBook })).isError).toBe(true);
    expect((await left.notebook("n3", { action: "append", bookId: rightBook, body: "x" })).isError).toBe(true);
    expect((await left.notebook("n4", { action: "accept", bookId: leftBook, body: "self" })).isError).toBe(true);

    await request(left, 50);
    await left.emit("tool_call", { toolName: "bash", toolCallId: "leak", input: { command: `echo "${enrolled.input.tasks[1].task}"` } });
    await left.emit("tool_result", { toolName: "bash", toolCallId: "leak", content: [{ type: "text", text: enrolled.input.tasks[0].task }], isError: false });
    const recorded = JSON.stringify(host.books.get(leftBook)!.entries);
    const tokens = enrolled.input.tasks.map((slot: any) => (parseEnrollmentMarker(slot.task) as any).token);
    for (const token of tokens) expect(recorded).not.toContain(token);
    expect(host.books.get(leftBook)!.entries.map((entry) => entry.kind)).toEqual(["tool-start", "tool-end"]);
  });

  test("an unenrolled child cannot issue a request, use tools, or act as a notebook parent", async () => {
    const child = ompSession("child-unenrolled", childAgent("Unenrolled"));
    await child.emit("before_agent_start", { prompt: "A task without a reservation", systemPrompt: [] });
    await request(child, 10);
    expect(child.state.aborted).toBe(2);
    expect((await child.emit("tool_call", {
      toolName: "read", toolCallId: "untracked-read", input: { path: "private.txt" },
    })).block).toBe(true);
    expect((await child.notebook("untracked-inspect", { action: "inspect" })).isError).toBe(true);

    const alternate = ompSession("child-alternate", childAgent("Alternate"));
    await request(alternate, 10);
    expect(alternate.state.aborted).toBe(2);
    expect((await alternate.emit("tool_call", {
      toolName: "task", toolCallId: "untracked-spawn", input: { task: "nested", solutionSpace: "bounded" },
    })).block).toBe(true);
  });
});

describe("named familiar role lessons", () => {
  const SHARED = "familiar-role:shared";
  const BUILDER = "familiar-role:builder";

  test("every familiar wake renders the delivered bodies whole beside its wake, resume included", async () => {
    // Three times the Host's 12,000-character wake clip; the end marker proves nothing was cut.
    const long = `${"Raise one bounded vertical piece. ".repeat(1_100)}END-OF-LESSON-7`;
    host.hooks.onOpen = () => ({
      familiarLessons: {
        tags: [SHARED, BUILDER],
        ids: [3, 7],
        lessons: [{ id: 3, title: "Shared method", lesson: "Report outcomes briefly." }, { id: 7, title: "Builder method", lesson: long }],
      },
    });
    const parent = ompSession("parent-familiar", parentAgent);
    const enrolled = await spawn(parent, "call-familiar", { agent: "lavra-dragonling", task: "raise the wall", solutionSpace: "s" });
    const { child, started } = await openChild("child-familiar", enrolled.input.task, "lavra-dragonling");
    expect(started.message.customType).toBe(WORKER_WAKE_MESSAGE);
    const initial = await child.emit("context", { messages: [{ role: "custom", ...started.message }] });
    const content: string = initial.messages[0].content;
    expect(content).toContain(`(${SHARED}, ${BUILDER})`);
    expect(content).toContain("Lesson ids: 3, 7.");
    expect(content).toContain("[Lesson 3] Shared method\nReport outcomes briefly.");
    expect(content).toContain(`[Lesson 7] Builder method\n${long}`);
    await request(child, 100);
    expect(child.state.aborted).toBe(0);
    expect(host.actions("open").every((call) => call.params.acceptsFamiliarLessons === true)).toBe(true);

    const resumed = await child.emit("before_agent_start", { prompt: "follow-up from parent", systemPrompt: [] });
    expect(resumed.message.customType).toBe(WORKER_WAKE_MESSAGE);
    const progress = { role: "assistant", content: "The first boundary is verified." };
    const currentWake = { role: "custom", ...resumed.message };
    const predecessorWake = { role: "custom", customType: WORKER_WAKE_MESSAGE, content: "Predecessor handoff: preserve the approval transaction." };
    const transcript = [predecessorWake, { role: "custom", ...started.message }, progress, currentWake];
    const provider = await child.emit("context", { messages: transcript });
    expect(provider.messages[0].content).toBe(content);
    expect(provider.messages.slice(1)).toEqual(transcript);
    for (const messages of [[progress], provider.messages]) {
      const restored = await child.emit("context", { messages });
      expect(restored.messages.filter((message: any) => message.customType === "athanor-familiar-lessons").map((message: any) => message.content)).toEqual([content]);
      expect(restored.messages.slice(1)).toEqual(messages.filter((message: any) => message.customType !== "athanor-familiar-lessons"));
    }
  });

  test("a refused, malformed, or omitted delivery refuses the worker before it binds", async () => {
    const parent = ompSession("parent-bare", parentAgent);
    host.hooks.onOpen = () => { throw new Refusal("familiar_lessons_missing"); };
    const missing = await spawn(parent, "call-bare", { agent: "talha-dragonling", task: "cut the beam", solutionSpace: "s" });
    const { child: bare, started: refused } = await openChild("child-bare", missing.input.task, "talha-dragonling");
    expect(refused.message.customType).toBe(WORKER_NOTICE_MESSAGE);
    expect(refused.message.content).toContain("familiar_lessons_missing");
    await request(bare, 100);
    expect(bare.state.aborted).toBe(2);
    expect((await bare.emit("tool_call", { toolName: "read", toolCallId: "bare-read", input: { path: "a" } })).block).toBe(true);

    host.hooks.onOpen = () => ({ familiarLessons: { tags: [SHARED], ids: [3], lessons: [{ id: 3, title: "Shared method", lesson: "  " }] } });
    const hollow = await spawn(parent, "call-hollow", { agent: "kodo-kitten", task: "sweep the hall", solutionSpace: "s" });
    const { child, started } = await openChild("child-hollow", hollow.input.task, "kodo-kitten");
    expect(started.message.customType).toBe(WORKER_NOTICE_MESSAGE);
    expect(started.message.content).toContain("malformed familiar lessons");
    await request(child, 100);
    expect(child.state.aborted).toBe(2);
    // No binding was persisted, so a revived session cannot resume this worker without its lessons.
    expect(child.entries.some((entry) => entry.data?.stage === "bound")).toBe(false);

    // A Host older than the contract omits the field; the adapter never guesses which agents need lessons.
    host.hooks.onOpen = () => ({});
    const legacy = await spawn(parent, "call-legacy", { agent: "task", task: "plain work", solutionSpace: "s" });
    const { child: unchecked, started: legacyStart } = await openChild("child-legacy", legacy.input.task);
    expect(legacyStart.message.customType).toBe(WORKER_NOTICE_MESSAGE);
    expect(legacyStart.message.content).toContain("omitted familiarLessons");
    await request(unchecked, 100);
    expect(unchecked.state.aborted).toBe(2);
  });

  test("a familiar's successor keeps the predecessor's agent by default", async () => {
    host.hooks.onOpen = () => ({ familiarLessons: { tags: [SHARED], ids: [3], lessons: [{ id: 3, title: "Shared method", lesson: "Report outcomes briefly." }] } });
    const parent = ompSession("parent-familiar-heir", parentAgent);
    const enrolled = await spawn(parent, "call-familiar-heir", { agent: "kodo-kitten", task: "sweep the hall", solutionSpace: "s" });
    const { child } = await openChild("child-familiar-heir", enrolled.input.task, "kodo-kitten");
    await request(child, 610);
    await yieldCall(child, "y-familiar-heir", { status: "success", data: { done: "hall swept" } });
    const [instance] = [...host.instances.values()];
    expect(instance.state).toBe("retired");
    await parent.notebook("succ-familiar-heir", { action: "successor", bookId: instance.bookId, instanceId: instance.instanceId });
    expect(host.actions("prepare").at(-1)!.params.agentName).toBe("kodo-kitten");
  });
});

test("Eval worker identities remain parent-scoped and recover for gu projection", async () => {
  const parent = ompSession("parent-gu-projection", parentAgent);
  await spawn(parent, "eval-gu-call", {
    tasks: [
      { agent: "gu-sonnet", task: "read one bounded grain", solutionSpace: "exact read" },
      { agent: "scout", task: "read a separate boundary", solutionSpace: "exact read" },
    ],
  });
  const delivery = {
    role: "custom", customType: "async-result", content: "Native worker report",
    details: { jobs: [{ jobId: "gu-native-collision", agentId: "gu-native", type: "task", status: "completed" }] },
  };
  const messages = [delivery];
  expect(compactGuMessages(messages, workerTaskOrigins(parent.id))).toBe(messages);

  events.emit("task:subagent:lifecycle", { id: "gu-native", parentToolCallId: "eval-gu-call", index: 0, status: "started" });
  events.emit("task:subagent:lifecycle", { id: "ordinary-native", parentToolCallId: "eval-gu-call", index: 1, status: "started" });
  const projected = compactGuMessages(messages, workerTaskOrigins(parent.id));
  expect(projected[0].content).toContain("agent://gu-native");
  expect(projected[0].content).not.toContain("agent://gu-native-collision");
  expect(compactGuMessages(messages, workerTaskOrigins("different-parent"))).toBe(messages);
  const ordinary = [{ ...delivery, details: { jobs: [{ ...delivery.details.jobs[0], agentId: "ordinary-native" }] } }];
  expect(compactGuMessages(ordinary, workerTaskOrigins(parent.id))).toBe(ordinary);

  __workerLifecycleTest.restartProcess();
  bus.clear();
  const revived = ompSession(parent.id, parentAgent, parent.entries);
  await revived.emit("session_start", {});
  expect(compactGuMessages(messages, workerTaskOrigins(parent.id))[0].content).toBe(projected[0].content);
  expect(delivery.content).toBe("Native worker report");
});
