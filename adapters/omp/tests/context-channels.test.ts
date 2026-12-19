// Issue #122 adapter contract:
//   Channel 1 (systemPrompt): frozen session-level `system_prompt_appendix`
//   appended after `<project-context>` in `before_agent_start`, refreshed only
//   on hash change or `session_compact`, with an idempotent
//   `before_provider_request` backstop for idle wakes and handoff.
//
//   Channel 2 (before_agent_start { message }): persisted per-turn
//   `turn_message` deduplicated by hash, emitting 0 bytes when null/unchanged.
//
//   Zero `pi.on("context")` Athanor block re-splicing: proved directly through
//   OMP's real `ExtensionRunner.emitContext` and `isPerCallContextMessage`.

import { afterEach, beforeEach, expect, test } from "bun:test";
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { z } from "zod";
import { isPerCallContextMessage } from "@oh-my-pi/pi-ai/utils/block-symbols";
import { ExtensionRunner } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/runner";
import { SessionManager } from "@oh-my-pi/pi-coding-agent/session/session-manager";

import solarisaelHouseProof from "../index.ts";
import {
  DEFAULT_TURN_CONTEXT_TYPE,
  type SystemPromptAppendix,
  type TurnContextMessage,
} from "../house-proof/context.ts";
import {
  appendSystemPromptAppendix,
  ensureProviderPayloadAppendix,
  resetSessionContextState,
} from "../house-proof/session-context.ts";
import { registerTopLevelSession, retireTopLevelSession } from "../house-proof/top-level-session-fence.ts";

const ROOM_KEY = "channels-room";
const ROOM = path.join(tmpdir(), "athanor-context-channels", ROOM_KEY);

type Handler = (event: any, ctx: any) => Promise<any> | any;

function registerAdapter(sessionManager: SessionManager): Map<string, Handler[]> {
  const handlers = new Map<string, Handler[]>();
  const pi = {
    zod: z,
    setLabel() {},
    on(name: string, handler: Handler) {
      handlers.set(name, [...(handlers.get(name) ?? []), handler]);
    },
    appendEntry(customType: string, data: unknown) {
      sessionManager.appendCustomEntry(customType, data);
    },
    events: { on: () => () => {} },
    registerMessageRenderer() {},
    registerCommand() {},
    registerTool() {},
  };

  solarisaelHouseProof(pi as any);

  return handlers;
}

function fakeHost() {
  let appendix: SystemPromptAppendix | null | undefined = null;
  let turnMessage: TurnContextMessage | null | undefined = null;
  let legacyBlocks: Array<Record<string, unknown>> = [];
  let failPrepare = false;
  const prepareCalls: Array<Record<string, any>> = [];
  const compactInvalidations: string[] = [];

  const server = Bun.serve({
    port: 0,
    hostname: "127.0.0.1",
    fetch(request, server) {
      if (server.upgrade(request)) return;
      return new Response("not a websocket", { status: 400 });
    },
    websocket: {
      message(socket, data) {
        const command = JSON.parse(String(data));
        const type = String(command.command_or_event_type ?? "");
        const reply = (kind: string, extra: Record<string, unknown>) =>
          socket.send(JSON.stringify({ correlation_id: command.message_id, command_or_event_type: kind, ...extra }));

        if (type === "athanor.organ.call" && command.organ_request?.operation === "orihon_mode") {
          reply("athanor.organ.result", {
            result: {
              ok: true, mode: "off", generation: "fixture-off",
              spirit: "ChannelSpirit", sourceSession: command.sender_session,
              defaults: { mode: "off" }, supportedModes: ["off", "log", "fold"],
            },
          });
          return;
        }

        if (type === "athanor.room.state") {
          reply("athanor.room.state_result", { result: { room: ROOM_KEY, operator: "Sol", embodiedSpirit: "ChannelSpirit" } });
          return;
        }

        if (type === "athanor.context.lesson_plan") {
          reply("athanor.context.lesson_planned", {
            result: { token: "plan-1", turnId: command.context_prepare.turnId, rules: [], warnings: [], requiresCredential: false },
          });
          return;
        }

        if (type === "athanor.recall_policy.invalidate") {
          compactInvalidations.push(String(command.compaction_summary ?? ""));
          reply("athanor.recall_policy.command_accepted", {});
          return;
        }

        if (type === "athanor.context.prepare") {
          prepareCalls.push(command.context_prepare);

          if (failPrepare) {
            reply(`${type}.command_refused`, { reason: "host temporarily unavailable" });
            return;
          }

          reply("athanor.context.prepared", {
            result: {
              turns: legacyBlocks.length > 0
                ? [{ turnId: command.context_prepare.turnId, blocks: legacyBlocks }]
                : [],
              replayed: false,
              nativeOwned: true,
              adoption: "native",
              invalidationReason: null,
              activities: [],
              warnings: [],
              system_prompt_appendix: appendix,
              turn_message: turnMessage,
            },
          });
          return;
        }

        reply(`${type}.command_refused`, { reason: "unhandled by fixture" });
      },
    },
  });

  process.env.ATHANOR_HOST_URL = `ws://127.0.0.1:${server.port}`;

  return {
    server,
    prepareCalls,
    compactInvalidations,
    setAppendix: (next: SystemPromptAppendix | null | undefined) => { appendix = next; },
    setTurnMessage: (next: TurnContextMessage | null | undefined) => { turnMessage = next; },
    setLegacyBlocks: (blocks: Array<Record<string, unknown>>) => { legacyBlocks = blocks; },
    setFailPrepare: (fail: boolean) => { failPrepare = fail; },
  };
}

let sessionManager: SessionManager;
let session = "";
let host: ReturnType<typeof fakeHost>;
let handlers: Map<string, Handler[]>;

const ENV = ["ATHANOR_HOST_URL", "ATHANOR_HOST_TOKEN", "ATHANOR_HOST_HOUSE_ID", "ATHANOR_DISABLE_INSULA"];
const savedEnv: Record<string, string | undefined> = {};

beforeEach(() => {
  for (const key of ENV) savedEnv[key] = process.env[key];
  process.env.ATHANOR_HOST_TOKEN = "test-token";
  process.env.ATHANOR_HOST_HOUSE_ID = "solarisael";
  process.env.ATHANOR_DISABLE_INSULA = "1";
  rmSync(path.dirname(ROOM), { recursive: true, force: true });
  mkdirSync(ROOM, { recursive: true });
  writeFileSync(path.join(ROOM, "active_spirit.md"), "# Active Spirit: ChannelSpirit\n", "utf8");
  resetSessionContextState();
  sessionManager = SessionManager.inMemory(ROOM);
  session = sessionManager.getSessionId();
  registerTopLevelSession(ROOM_KEY, session);
  host = fakeHost();
  handlers = registerAdapter(sessionManager);
});

afterEach(async () => {
  host.server.stop(true);
  retireTopLevelSession(ROOM_KEY, session);
  resetSessionContextState();
  await sessionManager.close();
  for (const [key, value] of Object.entries(savedEnv)) {
    if (value === undefined) delete process.env[key];
    else process.env[key] = value;
  }
  rmSync(path.dirname(ROOM), { recursive: true, force: true });
});

function ctx(extra: Record<string, unknown> = {}) {
  return {
    cwd: ROOM,
    mode: "tui",
    agent: { kind: "main", name: "ChannelSpirit" },
    sessionManager,
    ui: { notify() {} },
    ...extra,
  };
}

async function emitBeforeAgentStart(
  prompt: string,
  systemPrompt: string[] | string = ["Core OMP prompt.", "<project-context>\nRoom AGENTS.md\n</project-context>"],
  context = ctx(),
  reason: "prompt" | "revive" = "prompt",
) {
  let currentSystemPrompt: string[] | string = systemPrompt;
  let systemPromptChanged = false;
  const messages: any[] = [];

  for (const handler of handlers.get("before_agent_start") ?? []) {
    const result = await handler({ type: "before_agent_start", reason, prompt, systemPrompt: currentSystemPrompt }, context);

    if (result?.message) messages.push(result.message);
    if (result?.systemPrompt !== undefined) {
      currentSystemPrompt = result.systemPrompt;
      systemPromptChanged = true;
    }
  }

  return { systemPrompt: systemPromptChanged ? currentSystemPrompt : undefined, messages };
}

async function emitBeforeProviderRequest(payload: unknown, api: string, context = ctx()) {
  let current = payload;

  for (const handler of handlers.get("before_provider_request") ?? []) {
    const replacement = await handler({ type: "before_provider_request", payload: current }, { ...context, model: { api } });

    if (replacement !== undefined) current = replacement;
  }

  return current;
}

async function emitContext(messages: any[], context = ctx()): Promise<any[] | undefined> {
  let current: any[] | undefined;

  for (const handler of handlers.get("context") ?? []) {
    const result = await handler({ type: "context", messages: current ?? messages }, context);

    if (result?.messages) current = result.messages;
  }

  return current;
}

async function emitSessionCompact(summary = "Compacted session.", context = ctx()) {
  for (const handler of handlers.get("session_compact") ?? []) {
    await handler({ type: "session_compact", summary }, context);
  }
}

async function emitAgentEnd(messages: any[], context = ctx()) {
  for (const handler of handlers.get("agent_end") ?? []) {
    await handler({ type: "agent_end", messages }, context);
  }
}

test("Channel 1: appends system_prompt_appendix trailing after <project-context>, caches by hash, and refreshes on hash change or compaction", async () => {
  const basePrompt = ["Core OMP prompt.", "<project-context>\nRoom AGENTS.md\n</project-context>"];
  const v1 = "## Identity\nChannelSpirit with Sol in channels-room.";

  host.setAppendix({ text: v1, hash: "hash-v1", mode: "conversation" });

  const turn1 = await emitBeforeAgentStart("hi", basePrompt);
  expect(turn1.systemPrompt).toEqual([...basePrompt, v1]);
  expect(turn1.messages).toEqual([]);
  await emitAgentEnd([{ role: "user", content: [{ type: "text", text: "hi" }] }]);

  // Same hash: cached frozen copy wins byte-for-byte even if text were mutated without bumping hash.
  host.setAppendix({ text: "DRIFTED TEXT UNDER SAME HASH", hash: "hash-v1", mode: "conversation" });
  const turn2 = await emitBeforeAgentStart("still chatting", basePrompt);
  expect(turn2.systemPrompt).toEqual([...basePrompt, v1]);
  await emitAgentEnd([]);

  // New hash (e.g. pulse edited or mode switched): refreshes immediately.
  const v2 = "## Identity\nChannelSpirit in work mode.\nUse lessons before risky edits.";
  host.setAppendix({ text: v2, hash: "hash-v2", mode: "work" });
  const turn3 = await emitBeforeAgentStart("let's patch this", basePrompt);
  expect(turn3.systemPrompt).toEqual([...basePrompt, v2]);
  await emitAgentEnd([]);

  // Compaction invalidates the frozen cache so even the same hash reloads fresh bytes.
  await emitSessionCompact("summary after handoff");
  const v2Refreshed = "## Identity\nChannelSpirit after compaction.\nLatest paper boat attached.";
  host.setAppendix({ text: v2Refreshed, hash: "hash-v2", mode: "work" });
  const postCompact = await emitBeforeAgentStart("continue", basePrompt);
  expect(postCompact.systemPrompt).toEqual([...basePrompt, v2Refreshed]);
});

test("Channel 1: supports string systemPrompt callers, skips workers and revive, and never duplicates", async () => {
  const appendix = "## Identity\nChannelSpirit.";

  expect(appendSystemPromptAppendix("<project-context>room</project-context>", appendix))
    .toBe("<project-context>room</project-context>\n\n## Identity\nChannelSpirit.");
  expect(appendSystemPromptAppendix(`<project-context>room</project-context>\n\n${appendix}`, appendix))
    .toBeUndefined();
  expect(appendSystemPromptAppendix(["core", "<project-context>room</project-context>", appendix], appendix))
    .toBeUndefined();

  host.setAppendix({ text: appendix, hash: "hash-1", mode: "conversation" });

  // Workers and revive events never receive the room spirit appendix or room turn_message.
  host.setTurnMessage({ text: "## Recalled notes\n- Room-only note.", hash: "room-only-hash" });
  const workerCtx = ctx({ agent: { kind: "sub", name: "worker", parentId: "Main" } });
  const workerStart = await emitBeforeAgentStart("worker task", ["Worker core."], workerCtx);
  expect(workerStart.systemPrompt).toBeUndefined();
  expect(workerStart.messages.some((message) => message?.customType === DEFAULT_TURN_CONTEXT_TYPE)).toBe(false);

  const reviveStart = await emitBeforeAgentStart("", ["Core."], ctx(), "revive");
  expect(reviveStart.systemPrompt).toBeUndefined();
  expect(reviveStart.messages).toEqual([]);
});

test("Channel 1 backstop: before_provider_request injects appendix on idle wakes and handoff, and is idempotent across all providers", async () => {
  const appendix = "## Identity\nChannelSpirit with Sol.";

  host.setAppendix({ text: appendix, hash: "hash-backstop", mode: "conversation" });

  // Idle wake (no before_agent_start): context prepares and caches appendix without splicing messages.
  const wakeSay = {
    role: "custom",
    customType: "athanor-chat-say",
    content: "<athanor-attention>\nChat surface message from Sol (say say-42).\n</athanor-attention>\nhey there",
    display: true,
    attribution: "agent",
    details: { sayId: "say-42", sequence: 1 },
    timestamp: 1,
  };

  expect(await emitContext([wakeSay])).toBeUndefined();

  // 1. Anthropic Messages: appends after <project-context>, leaves existing cache_control intact, idempotent on 2nd pass.
  const anthropicIn = {
    system: [
      { type: "text", text: "Core OMP prompt.", cache_control: { type: "ephemeral" } },
      { type: "text", text: "<project-context>room</project-context>" },
    ],
    messages: [],
  };
  const anthropicOut = await emitBeforeProviderRequest(anthropicIn, "anthropic-messages") as any;
  expect(anthropicOut.system).toHaveLength(3);
  expect(anthropicOut.system[0].cache_control).toEqual({ type: "ephemeral" });
  expect(anthropicOut.system[2]).toEqual({ type: "text", text: appendix });
  // Original input was not mutated in place.
  expect(anthropicIn.system).toHaveLength(2);
  // Idempotent on second invocation (and on normal turns where before_agent_start already appended it).
  expect(ensureProviderPayloadAppendix(anthropicOut, "anthropic-messages", appendix)).toBeUndefined();

  // 2. OpenAI Codex Responses (unchained Lite): inserts after leading developer items, before user turn.
  const codexIn = {
    input: [
      { type: "additional_tools", role: "developer", tools: [] },
      { type: "message", role: "developer", content: [{ type: "input_text", text: "Core OMP prompt." }] },
      { type: "message", role: "developer", content: [{ type: "input_text", text: "<project-context>room</project-context>" }] },
      { type: "message", role: "user", content: [{ type: "input_text", text: "hey there" }] },
    ],
  };
  const codexOut = await emitBeforeProviderRequest(codexIn, "openai-codex-responses") as any;
  expect(codexOut.input).toHaveLength(5);
  expect(codexOut.input[3]).toEqual({
    type: "message",
    role: "developer",
    content: [{ type: "input_text", text: appendix }],
  });
  expect(codexOut.input[4].role).toBe("user");
  expect(ensureProviderPayloadAppendix(codexOut, "openai-codex-responses", appendix)).toBeUndefined();

  // Chained Codex WebSocket delta (previous_response_id, no instructions): untouched.
  const codexChained = {
    type: "response.create",
    previous_response_id: "resp_123",
    input: [{ type: "message", role: "user", content: [{ type: "input_text", text: "next" }] }],
  };
  expect(ensureProviderPayloadAppendix(codexChained, "openai-codex-responses", appendix)).toBeUndefined();

  // 3. OpenAI Responses (string instructions vs leading developer items).
  const responsesString = { instructions: "Core.\n\n<project-context>room</project-context>", input: [{ role: "user", content: "hi" }] };
  const responsesStringOut = await emitBeforeProviderRequest(responsesString, "openai-responses") as any;
  expect(responsesStringOut.instructions).toBe(`Core.\n\n<project-context>room</project-context>\n\n${appendix}`);
  expect(ensureProviderPayloadAppendix(responsesStringOut, "openai-responses", appendix)).toBeUndefined();

  const responsesDev = {
    input: [
      { role: "developer", content: "<project-context>room</project-context>" },
      { role: "user", content: "hi" },
    ],
  };
  const responsesDevOut = await emitBeforeProviderRequest(responsesDev, "openai-responses") as any;
  expect(responsesDevOut.input[1]).toEqual({ role: "developer", content: appendix });
  expect(ensureProviderPayloadAppendix(responsesDevOut, "openai-responses", appendix)).toBeUndefined();

  // 4. Google Interactions & Generative AI / Vertex.
  const interactionsIn = { system_instruction: "Core.\n\n<project-context>room</project-context>", input: [] };
  const interactionsOut = await emitBeforeProviderRequest(interactionsIn, "google-interactions") as any;
  expect(interactionsOut.system_instruction).toBe(`Core.\n\n<project-context>room</project-context>\n\n${appendix}`);
  expect(ensureProviderPayloadAppendix(interactionsOut, "google-interactions", appendix)).toBeUndefined();

  const geminiIn = { config: { systemInstruction: { parts: [{ text: "<project-context>room</project-context>" }] } }, contents: [] };
  const geminiOut = await emitBeforeProviderRequest(geminiIn, "google-generative-ai") as any;
  expect(geminiOut.config.systemInstruction.parts).toEqual([
    { text: "<project-context>room</project-context>" },
    { text: appendix },
  ]);
  expect(ensureProviderPayloadAppendix(geminiOut, "google-generative-ai", appendix)).toBeUndefined();

  // Gemini with cachedContent forbids systemInstruction; backstop refuses injection.
  const geminiCached = { config: { cachedContent: "cachedContents/abc" }, contents: [] };
  expect(ensureProviderPayloadAppendix(geminiCached, "google-generative-ai", appendix)).toBeUndefined();

  // 5. OpenAI Completions.
  const completionsIn = { messages: [{ role: "system", content: "Core." }, { role: "user", content: "hi" }] };
  const completionsOut = await emitBeforeProviderRequest(completionsIn, "openai-completions") as any;
  expect(completionsOut.messages[1]).toEqual({ role: "system", content: appendix });
  expect(ensureProviderPayloadAppendix(completionsOut, "openai-completions", appendix)).toBeUndefined();
});

test("Channel 2: turn_message emits via before_agent_start { message }, deduplicates by hash, omits null/empty, and resets on compact", async () => {
  host.setAppendix({ text: "## Identity\nChannelSpirit.", hash: "app-1", mode: "conversation" });

  // Null turn_message -> 0 bytes emitted.
  host.setTurnMessage(null);
  const t0 = await emitBeforeAgentStart("hello");
  expect(t0.messages).toEqual([]);
  await emitAgentEnd([]);

  // First non-null turn_message -> emitted with default customType, display: false, attribution: "agent".
  host.setTurnMessage({ text: "## Recalled notes\n- Tea preference (2026-11-02): prefers oolong.", hash: "turn-h1" });
  const t1 = await emitBeforeAgentStart("want some tea?");
  expect(t1.messages).toEqual([{
    customType: DEFAULT_TURN_CONTEXT_TYPE,
    content: "## Recalled notes\n- Tea preference (2026-11-02): prefers oolong.",
    display: false,
    attribution: "agent",
  }]);
  await emitAgentEnd([]);

  // Unchanged hash on next turn -> deduplicated, 0 bytes emitted.
  host.setTurnMessage({ text: "## Recalled notes\n- Tea preference (2026-11-02): prefers oolong.", hash: "turn-h1" });
  const t2 = await emitBeforeAgentStart("same topic");
  expect(t2.messages).toEqual([]);
  await emitAgentEnd([]);

  // New hash + explicit customType -> emitted.
  host.setTurnMessage({ text: "## Hallway Bell\n- family-hallway: 1 unread", hash: "turn-h2", customType: "athanor-turn-bell" });
  const t3 = await emitBeforeAgentStart("check hallway");
  expect(t3.messages).toEqual([{
    customType: "athanor-turn-bell",
    content: "## Hallway Bell\n- family-hallway: 1 unread",
    display: false,
    attribution: "agent",
  }]);
  await emitAgentEnd([]);

  // Whitespace-only text -> 0 bytes emitted.
  host.setTurnMessage({ text: "   \n  ", hash: "turn-blank" });
  const t4 = await emitBeforeAgentStart("blank check");
  expect(t4.messages).toEqual([]);
  await emitAgentEnd([]);

  // After session_compact, the same hash ("turn-h2") can emit again because pre-compaction history was compacted away.
  await emitSessionCompact("compacted");
  host.setTurnMessage({ text: "## Hallway Bell\n- family-hallway: 1 unread", hash: "turn-h2", customType: "athanor-turn-bell" });
  const t5 = await emitBeforeAgentStart("after compact");
  expect(t5.messages).toEqual([{
    customType: "athanor-turn-bell",
    content: "## Hallway Bell\n- family-hallway: 1 unread",
    display: false,
    attribution: "agent",
  }]);
});

test("Real OMP ExtensionRunner boundary: pi.on('context') never splices Athanor blocks and zero messages receive perCallContext taint", async () => {
  host.setAppendix({ text: "## Identity\nChannelSpirit.", hash: "app-real", mode: "work" });
  host.setTurnMessage({ text: "## Recalled notes\n- Real boundary proof.", hash: "turn-real" });
  // Even if a Host payload still includes legacy turns blocks, adapter context hook must never splice them.
  host.setLegacyBlocks([{
    kind: "presence-context",
    content: "LEGACY PRESENCE WALL THAT MUST NEVER BE SPLICED",
    details: { frameId: "f1" },
    timestamp: 1,
  }]);

  const extension = {
    path: "athanor-test",
    resolvedPath: "athanor-test",
    handlers,
    tools: new Map(),
    messageRenderers: new Map(),
    commands: new Map(),
    flags: new Map(),
    shortcuts: new Map(),
  };
  const runner = new ExtensionRunner(
    [extension as any],
    {} as any,
    ROOM,
    sessionManager,
    {} as any,
  );

  // Turn 1 via real runner.emitBeforeAgentStart.
  const started = await runner.emitBeforeAgentStart(
    "prove cache cleanliness",
    undefined,
    ["Core OMP prompt.", "<project-context>room</project-context>"],
  );
  expect(started?.systemPrompt).toEqual([
    "Core OMP prompt.",
    "<project-context>room</project-context>",
    "## Identity\nChannelSpirit.",
  ]);
  expect(started?.messages).toHaveLength(1);

  // OMP persists before_agent_start's returned message beside the user message.
  const history: any[] = [
    { role: "user", content: [{ type: "text", text: "prove cache cleanliness" }], attribution: "user", timestamp: 1 },
    { role: "custom", ...started!.messages![0]!, timestamp: 2 },
  ];

  // Run OMP's real emitContext: zero Athanor blocks spliced, zero perCallContext marks.
  const afterContext = await runner.emitContext(history);
  expect(afterContext).toHaveLength(2);
  expect(afterContext.some((msg: any) => msg?.customType === "athanor-presence-context")).toBe(false);
  expect(afterContext.every((msg: any) => !isPerCallContextMessage(msg))).toBe(true);

  // Positive control: a context handler that DOES splice a fresh message gets stamped by OMP.
  const splicingRunner = new ExtensionRunner(
    [{
      ...extension,
      handlers: new Map<string, Handler[]>([
        ["context", [(event: any) => ({
          messages: [...event.messages, { role: "custom", customType: "spliced-control", content: "control", display: false, timestamp: 3 }],
        })]],
      ]),
    } as any],
    {} as any,
    ROOM,
    sessionManager,
    {} as any,
  );
  const splicedOut = await splicingRunner.emitContext(history);
  expect(splicedOut).toHaveLength(3);
  expect(isPerCallContextMessage(splicedOut[2]!)).toBe(true);
});
