import { afterEach, expect, test } from "bun:test";
import { mkdtempSync, mkdirSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { installParentLessons } from "../house-proof/parent-lessons.ts";
import { TtsrManager } from "@oh-my-pi/pi-coding-agent/export/ttsr";
import { installLessonTtsrBridge, releaseLessonTtsrSession } from "../house-proof/lesson-ttsr.ts";

const dirs: string[] = [];
afterEach(() => { for (const dir of dirs.splice(0)) rmSync(dir, { recursive: true, force: true }); });
function fixture() {
  const cwd = mkdtempSync(path.join(tmpdir(), "parent-edit-"));
  dirs.push(cwd);
  const root = path.join(cwd, "checkout");
  mkdirSync(path.join(root, "lessons"), { recursive: true });
  const ctx = { cwd, agent: { kind: "main" } };
  const b = { room: "test", spirit: "test", session: "one" };
  const hooks = new Map<string, Function>();
  const calls: string[] = [];
  const load = async (_binding: any, project: string, stages: readonly string[]) => {
    calls.push(project);
    return `Canonical ${project}: ${stages.join("+")}: body through the very last character.`;
  };
  installParentLessons({ on: (k: string, f: Function) => hooks.set(k, f) }, load, () => ({ binding: b, context: {} as any }));
  const emit = (k: string, e: any) => hooks.get(k)!(e, ctx);
  const write = (p: string) => emit("tool_call", { toolName: "write", toolCallId: "w", input: { path: p, content: "value" } });
  return { root, cwd, ctx, calls, emit, write, b };
}

test("a cross-checkout write needs the complete packet in a model request; a tool schema cannot stand in for it", async () => {
  const f = fixture();
  const target = path.join(f.root, "new", "sub", "x.ts");
  expect(await f.write(target)).toMatchObject({ block: true });
  const ctx = await f.emit("context", { messages: [] });
  const text = ctx.messages.at(-1).content;
  expect(text).toContain("start+plan+build");
  await f.emit("before_provider_request", { payload: { tools: [{ description: text }], input: [{ role: "user", content: text.slice(0, -1) }] } });
  expect(await f.write(target)).toMatchObject({ block: true });
  await f.emit("before_provider_request", { payload: { input: [{ role: "developer", content: [{ type: "input_text", text }] }] } });
  expect(await f.write(target)).toMatchObject({ block: true });
  const call = { type: "toolCall", id: "w", name: "write" };
  await f.emit("message_update", { message: { content: [call] }, assistantMessageEvent: { type: "toolcall_end", contentIndex: 0, toolCall: call } });
  expect(await f.write(target)).toBeUndefined();
  expect(await f.write(target)).toBeUndefined();
  expect(f.calls).toEqual([f.root]);
  f.b.session = "another";
  expect(await f.write(target)).toMatchObject({ block: true });
});

test.each(["eval", "write"])("a delivered %s retry can run before queued toolcall_end and message_end", async name => {
  const f = fixture();
  const target = path.join(f.root, "note.txt");
  const manager = { getSessionId: () => f.b.session };
  const retry = { type: "toolCall", name, id: "retry" };

  class AgentSession {
    sessionManager = manager;
    ttsrManager = new TtsrManager({ enabled: true, repeatMode: "once" });
    agent = { state: { streamMessage: { role: "assistant", content: [retry] } } };
    getContextUsage() { return { tokens: 1 }; }
  }

  f.b.session = crypto.randomUUID();
  Object.assign(f.ctx, { sessionManager: manager });
  installLessonTtsrBridge({ pi: { AgentSession } });
  new AgentSession().getContextUsage();

  try {
    expect(await f.write(target)).toMatchObject({ block: true });

    const { messages } = await f.emit("context", { messages: [] });
    const packet = messages.at(-1).content;
    await f.emit("before_provider_request", { payload: { messages: [{ role: "user", content: packet }] } });

    const write = { toolName: "write", input: { path: target, content: "changed" } };

    expect(await f.emit("tool_call", { ...write, toolCallId: "old" })).toMatchObject({ block: true });

    if (name === "eval") {
      await f.emit("tool_call", { toolName: "eval", toolCallId: retry.id, input: {} });
      expect(await f.emit("tool_call", { ...write, toolCallId: "child", parentToolCallId: "stale" })).toMatchObject({ block: true });
      expect(await f.emit("tool_call", { ...write, toolCallId: "child", parentToolCallId: retry.id })).toBeUndefined();
    } else {
      expect(await f.emit("tool_call", { ...write, toolCallId: retry.id })).toBeUndefined();
    }
  } finally {
    releaseLessonTtsrSession(f.b.session);
  }
});

test.each(["hashline", "open"])("a multi-file %s edit cannot borrow delivery from a sibling checkout", async (format) => {
  const f = fixture();
  const other = path.join(f.cwd, "second");
  mkdirSync(path.join(other, "lessons"), { recursive: true });
  const input = format === "hashline"
    ? `[${f.root}/a#1234]\nREM\n[${other}/b#ABCD]\nREM`
    : `@@:open ${f.root}/first file.ts\n@@:find\nold\n@@:rep\nnew\n@@:open ${other}/b.ts\n@@:find\nold\n@@:rep\nnew`;
  const patch = { toolName: "edit", toolCallId: "e", input: { input } };
  expect(await f.emit("tool_call", patch)).toMatchObject({ block: true });
  const { messages } = await f.emit("context", { messages: [] });
  await f.emit("before_provider_request", { payload: { messages: [{ role: "user", content: messages[0].content }] } });
  const response = { message: { role: "assistant", stopReason: "toolUse", content: [{ type: "toolCall", id: "e", name: "edit" }] } };
  await f.emit("message_end", response);
  expect(await f.emit("tool_call", patch)).toMatchObject({ block: true });
  await f.emit("before_provider_request", { payload: { messages: messages.map((m: any) => ({ role: "user", content: m.content })) } });
  await f.emit("message_end", response);
  expect(await f.emit("tool_call", patch)).toBeUndefined();
});

async function admits(payload: (text: string) => any) {
  const f = fixture();
  const target = path.join(f.root, "x.ts");
  await f.write(target);
  const { messages } = await f.emit("context", { messages: [] });
  await f.emit("before_provider_request", { payload: payload(messages.at(-1).content) });
  await f.emit("message_end", { message: { role: "assistant", stopReason: "toolUse", content: [{ type: "toolCall", id: "w", name: "write" }] } });
  return (await f.write(target)) === undefined;
}

test.each<[string, (t: string) => any, boolean]>([
  ["interactions user_input", t => ({ input: [{ type: "user_input", content: [{ type: "text", text: t }] }] }), true],
  ["interactions string user_input", t => ({ input: [{ type: "user_input", content: t }] }), true],
  ["interactions system_instruction", t => ({ system_instruction: { parts: [{ text: t }] } }), true],
  ["interactions truncated user_input", t => ({ input: [{ type: "user_input", content: [{ type: "text", text: t.slice(0, -1) }] }] }), false],
  ["interactions model_output", t => ({ input: [{ type: "model_output", content: [{ type: "text", text: t }] }] }), false],
  ["interactions function_result", t => ({ input: [{ type: "function_result", result: t, content: t }] }), false],
  ["generative user contents", t => ({ contents: [{ role: "user", parts: [{ text: t }] }] }), true],
  ["vertex config.systemInstruction", t => ({ config: { systemInstruction: { parts: [{ text: t }] } } }), true],
  ["generative systemInstruction string", t => ({ systemInstruction: t }), true],
  ["generative model contents", t => ({ contents: [{ role: "model", parts: [{ text: t }] }] }), false],
  ["generative functionResponse", t => ({ contents: [{ role: "user", parts: [{ functionResponse: { name: "read", response: { output: t } }, text: t }] }] }), false],
  ["generative thought", t => ({ contents: [{ role: "user", parts: [{ thought: true, text: t }] }] }), false],
  ["generative tool schema", t => ({ tools: [{ functionDeclarations: [{ description: t }] }], contents: [{ role: "user", parts: [{ text: t.slice(0, -1) }] }] }), false],
])("Gemini %s delivery admission", async (_name, payload, expected) => {
  expect(await admits(payload)).toBe(expected);
});

test("an unstaged target and subagent remain untouched; an alias to a staged directory requires delivery", async () => {
  const f = fixture();
  expect(await f.write(path.join(f.cwd, "plain.txt"))).toBeUndefined();
  expect(await f.write("local://receipt.txt")).toBeUndefined();
  f.ctx.agent.kind = "sub";
  expect(await f.write(path.join(f.root, "x"))).toBeUndefined();
  expect(f.calls).toEqual([]);
  f.ctx.agent.kind = "main";
  symlinkSync(f.root, path.join(f.cwd, "alias"), "junction");
  expect(await f.write("alias/x")).toMatchObject({ block: true });
  expect(f.calls).toEqual([f.root]);
});
