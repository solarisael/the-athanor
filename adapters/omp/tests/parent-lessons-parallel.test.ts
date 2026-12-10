// The parent lesson gate under OMP 19.4.x parallel tool execution. One assistant reply
// carries two gated calls (a write and an edit) as the session's first parent edit.
// Every call is refused until the complete packet rode a model request, then each is admitted.
//
// The first case runs the real OMP Agent loop against a loopback Responses endpoint, with the
// registered handlers wired where AgentSession wires them: tool_call in `beforeToolCall`,
// `context` in transformContext, `before_provider_request` in onPayload, message_update and
// message_end from the agent's event stream. The second case calls the registered tool_call
// handler concurrently, the path ExtensionToolWrapper takes when the loop did not emit it.

import { afterEach, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { Agent } from "@oh-my-pi/pi-agent-core";
import { streamOpenAIResponses } from "@oh-my-pi/pi-ai/providers/openai-responses";
import { buildModel } from "@oh-my-pi/pi-catalog/build";
import { z } from "zod";
import { installParentLessons } from "../house-proof/parent-lessons.ts";

const dirs: string[] = [];
afterEach(() => { for (const dir of dirs.splice(0)) rmSync(dir, { recursive: true, force: true }); });

function fixture() {
  const cwd = realpathSync(mkdtempSync(path.join(tmpdir(), "parent-parallel-")));
  dirs.push(cwd);
  const root = path.join(cwd, "checkout");
  mkdirSync(path.join(root, "lessons"), { recursive: true });
  const ctx = { cwd, agent: { kind: "main" } };
  const hooks = new Map<string, Function>();
  const loads: string[] = [];
  // A slow load keeps the first call suspended while its sibling arrives.
  const load = async (_b: any, project: string, stages: readonly string[]) => {
    loads.push(project);
    await Bun.sleep(25);
    return `Canonical ${project}: ${stages.join("+")}: body through the very last character.`;
  };
  installParentLessons({ on: (k: string, f: Function) => hooks.set(k, f) }, load,
    () => ({ binding: { room: "test", spirit: "test", session: "one" }, context: {} as any }));
  const emit = (k: string, e: any) => hooks.get(k)?.(e, ctx);
  return { cwd, root, emit, loads };
}

function sse(frames: any[]) {
  return new Response(frames.map(f => `event: ${f.type}\ndata: ${JSON.stringify(f)}\n\n`).join(""), {
    headers: { "Content-Type": "text/event-stream" },
  });
}

function toolReply(turn: number, root: string) {
  const calls = [
    { name: "write", arguments: JSON.stringify({ path: path.join(root, "a.ts"), content: "a" }) },
    { name: "edit", arguments: JSON.stringify({ input: `[${path.join(root, "b.ts")}#1234]\nREM` }) },
  ].map((c, i) => ({ type: "function_call", id: `fc_${turn}_${i}`, call_id: `call_${turn}_${i}`, status: "completed", ...c }));
  return sse([
    ...calls.flatMap((item, i) => [
      { type: "response.output_item.added", output_index: i, item: { ...item, status: "in_progress", arguments: "" } },
      { type: "response.function_call_arguments.delta", output_index: i, item_id: item.id, delta: item.arguments },
      { type: "response.output_item.done", output_index: i, item },
    ]),
    { type: "response.completed", response: { id: `resp_${turn}`, status: "completed", output: calls } },
  ]);
}

function textReply() {
  const item = { type: "message", id: "msg_done", role: "assistant", status: "completed",
    content: [{ type: "output_text", text: "Done.", annotations: [] }] };
  return sse([
    { type: "response.output_item.added", output_index: 0, item: { ...item, status: "in_progress", content: [] } },
    { type: "response.output_item.done", output_index: 0, item },
    { type: "response.completed", response: { id: "resp_done", status: "completed", output: [item] } },
  ]);
}

// AgentSession hands message_update to extensions through a microtask-drained queue
// (agent-session.ts #queueExtensionEvent), so "queued" models that lag behind the loop.
test.each(["direct", "queued"])("real Agent loop (%s updates): a parallel write+edit first reply is refused whole; the delivered reply runs both", async delivery => {
  const f = fixture();
  const wire: any[] = [];
  const endpoint = Bun.serve({ hostname: "127.0.0.1", port: 0, async fetch(req) {
    wire.push(await req.json());
    return wire.length <= 2 ? toolReply(wire.length, f.root) : textReply();
  } });
  const executed: string[] = [];
  const decisions: { id: string; block: boolean }[] = [];
  const tool = (name: string, parameters: z.ZodTypeAny) => ({
    name, label: name, description: `Fixture ${name}.`, parameters,
    async execute(id: string) {
      executed.push(id);
      await Bun.sleep(10);
      return { content: [{ type: "text", text: "ok" }], details: {} };
    },
  });
  try {
    const model = buildModel({ id: "loopback", name: "Loopback", api: "openai-responses", provider: "openai",
      baseUrl: `http://127.0.0.1:${endpoint.port}/v1`, reasoning: false, input: ["text"],
      cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 }, contextWindow: 128_000, maxTokens: 512 });
    const agent = new Agent({
      initialState: { model, systemPrompt: ["Fixture."], tools: [
        tool("write", z.object({ path: z.string(), content: z.string() })),
        tool("edit", z.object({ input: z.string() })),
      ] as any },
      transformContext: async (messages: any[]) => (await f.emit("context", { messages }))?.messages ?? messages,
      convertToLlm: (messages: any[]) => messages.flatMap(m => m.role === "custom"
        ? [{ role: "user", content: m.content, timestamp: m.timestamp }]
        : ["user", "assistant", "toolResult"].includes(m.role) ? [m] : []),
      streamFn: (_m: any, context: any, options: any) => streamOpenAIResponses(model, context, {
        apiKey: "fixture-only", maxTokens: 512, signal: options?.signal,
        onPayload: (payload: unknown) => f.emit("before_provider_request", { payload }),
      }),
    } as any);
    agent.beforeToolCall = async (ctx: any) => {
      const result = await f.emit("tool_call", { toolName: ctx.tool.name, toolCallId: ctx.toolCall.id, input: ctx.args });
      decisions.push({ id: ctx.toolCall.id, block: !!result?.block });
      return result?.block ? { block: true, reason: result.reason } : undefined;
    };
    const queue: any[] = [];
    let draining = false;
    const drain = async () => {
      while (queue.length) for (const event of queue.splice(0)) await f.emit(event.type, event);
      draining = false;
    };
    agent.subscribe(async (event: any) => {
      if (!["message_update", "message_end", "agent_end"].includes(event.type)) return;
      if (delivery === "direct" || event.type !== "message_update") return f.emit(event.type, event);
      await Promise.resolve();
      queue.push(event);
      if (!draining) { draining = true; queueMicrotask(() => void drain()); }
    });
    await agent.prompt("Change both files.");

    expect(wire).toHaveLength(3);
    const firstIds = decisions.filter(d => d.id.startsWith("call_1_"));
    const secondIds = decisions.filter(d => d.id.startsWith("call_2_"));
    expect(firstIds).toHaveLength(2);
    expect(firstIds.every(d => d.block)).toBe(true);
    expect(secondIds).toHaveLength(2);
    expect(secondIds.every(d => !d.block)).toBe(true);
    expect(executed.sort()).toEqual(secondIds.map(d => d.id).sort());
    expect(JSON.stringify(wire[0])).not.toContain("body through the very last character.");
    expect(JSON.stringify(wire[1])).toContain("body through the very last character.");
    expect(f.loads).toEqual([f.root]);
  } finally { await endpoint.stop(true); }
});

test("registered handler, concurrent: neither sibling passes while the first is awaited; both pass after delivery", async () => {
  const f = fixture();
  const call = (id: string, name: string) => name === "write"
    ? { toolName: "write", toolCallId: id, input: { path: path.join(f.root, "a.ts"), content: "a" } }
    : { toolName: "edit", toolCallId: id, input: { input: `[${path.join(f.root, "b.ts")}#1234]\nREM` } };

  const before = await Promise.all([f.emit("tool_call", call("w1", "write")), f.emit("tool_call", call("e1", "edit"))]);
  expect(before.map(r => r?.block)).toEqual([true, true]);
  expect(f.loads).toEqual([f.root]);

  const { messages } = await f.emit("context", { messages: [] });
  await f.emit("before_provider_request", { payload: { input: [{ role: "user", content: messages.at(-1).content }] } });
  const reply = [{ type: "toolCall", id: "w2", name: "write" }, { type: "toolCall", id: "e2", name: "edit" }];
  for (const [i, toolCall] of reply.entries()) {
    await f.emit("message_update", { message: { content: reply }, assistantMessageEvent: { type: "toolcall_end", contentIndex: i, toolCall } });
  }
  const after = await Promise.all([f.emit("tool_call", call("w2", "write")), f.emit("tool_call", call("e2", "edit"))]);
  expect(after).toEqual([undefined, undefined]);
  expect(f.loads).toEqual([f.root]);
});
