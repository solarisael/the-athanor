import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { ASIDE_ENTRY, installAsideBridge, sideRequest } from "../house-proof/aside/index.ts";
import { asideHistory } from "../house-proof/aside/history.ts";
import { replayRecords, sourceEntries } from "../house-proof/orihon/source.ts";
import { installParentLessons } from "../house-proof/parent-lessons.ts";

const binding = { room: "room", spirit: "Spirit", session: "one" };
const question = "where is the copper finch?";
const promptText = `<btw>\nThe user sent this while you work on the task in this conversation; answer briefly.\nQuestion:\n${question}\n</btw>\n`;
const working = { purpose: "btw", conversationKey: "btw:123:0", promptText };
const reply = { assistantMessage: { stopReason: "stop" }, replyText: "<inject>change the perch</inject>On the windowsill." };

function fixture(run: (args: any) => Promise<any>) {
  const manager = { getSessionId: () => binding.session };
  const ctx = { sessionManager: manager, agent: { kind: "main" } };
  const saved: any[] = [];
  const queries: string[] = [];
  class AgentSession {
    sessionManager = manager;
    runEphemeralTurn(args: any) { return run(args); }
  }
  const bind = installAsideBridge({ pi: { AgentSession } })!;
  const detach = bind(manager, {
    binding, current: () => true,
    lookup: async (_binding, query) => { queries.push(query); return "private recall evidence"; },
    save: (question, answer) => saved.push({ ...binding, question, answer }),
  });

  return { ctx, saved, queries, detach, session: new AgentSession() };
}

test("an early steer escapes side scope; only the original question and visible answer reach history and Orihon", async () => {
  const f = fixture(async args => {
    expect(sideRequest(f.ctx)?.session).toBe("one");
    expect(args.history.at(-1).content[0].text).toContain("private recall evidence");
    await args.onTextDelta(reply.replyText);
    args.onUsage({});
    expect(sideRequest(f.ctx)?.session).toBe("one");

    return reply;
  });
  const main = async () => { await Promise.resolve(); expect(sideRequest(f.ctx)).toBeUndefined(); };
  const result = await f.session.runEphemeralTurn({ ...working, onTextDelta: main, onUsage: () => expect(sideRequest(f.ctx)).toBeUndefined() });

  expect(result).toBe(reply);
  expect(f.queries).toEqual([question]);
  expect(f.saved).toEqual([{ ...binding, question, answer: "On the windowsill." }]);

  const page = { role: "user", attribution: "user", content: "work", timestamp: 1 };
  const next = { ...page, content: "ordinary follow-up", timestamp: 5 };
  const timestamp = new Date(3).toISOString();
  const entries = [
    { id: "a", parentId: null, timestamp, type: "message", message: page },
    { id: "b", parentId: "a", timestamp, type: "custom_message", customType: "btw-inject", display: true, attribution: "user", content: "change the perch" },
    { id: "c", parentId: "b", timestamp, type: "custom", customType: ASIDE_ENTRY, data: f.saved[0] },
  ];
  const history = asideHistory(entries, [page, next], binding)!.messages;

  expect(history[1]).toMatchObject({ role: "user", attribution: "agent" });
  expect(history[1].content).toContain(question);
  expect(history[2]).toBe(next);
  expect(asideHistory(entries, [next], binding)).toBeUndefined();
  expect(asideHistory(entries, [page], { ...binding, room: "elsewhere" })).toBeUndefined();
  expect(asideHistory([...entries, { type: "reset_boundary" }], [page], binding)).toBeUndefined();
  expect([...replayRecords(entries, "one", null, null)].map(({ record }) => [record.kind, record.parentUserId, record.text])).toEqual([
    ["user", null, "work"], ["work", "a:user", "change the perch"], ["note", "a:user", question], ["talk", "a:user", "On the windowsill."],
  ]);
  const other = sourceEntries({ sessionManager: { ...f.ctx.sessionManager, getEntries: () => entries } }, { ...binding, spirit: "Other" });
  expect(JSON.stringify(other.entries)).not.toContain(question);
});

test("manual /btw quoting the template and non-btw requests never query or persist", async () => {
  const f = fixture(async () => {
    expect(sideRequest(f.ctx)).toBeDefined();

    return reply;
  });
  await f.session.runEphemeralTurn({ ...working, promptText: `<btw>\nEphemeral side question\nQuestion:\n${promptText}\n</btw>` });
  await f.session.runEphemeralTurn({ ...working, purpose: "recap" });

  expect(f.saved).toEqual([]);
  expect(f.queries).toEqual([]);
});

test.each(["cancel", "detach"])("%s at the final token cannot leave a stale reply", async operation => {
  const cancel = new AbortController();
  const f = fixture(async () => {
    if (operation === "cancel") cancel.abort();
    else f.detach();

    return reply;
  });
  await expect(f.session.runEphemeralTurn({ ...working, signal: cancel.signal })).rejects.toThrow();
  expect(f.saved).toEqual([]);
});

test("#158: only the parent of the delivered eval response admits a nested write; a side request can neither admit nor revoke it", async () => {
  const root = mkdtempSync(path.join(tmpdir(), "aside-parent-"));
  const hooks = new Map<string, Function>();
  const emit = (name: string, event: any) => hooks.get(name)!(event, f.ctx);
  const packet = "stage instructions";
  const wire = () => emit("before_provider_request", { payload: { messages: [{ role: "user", content: packet }] } });
  const f = fixture(async () => {
    expect(emit("context", { messages: [] })).toBeUndefined();
    wire();

    return reply;
  });
  const write = (parentToolCallId: string) => emit("tool_call", {
    toolName: "write", toolCallId: "js-write-child", parentToolCallId, input: { path: path.join(root, "data.txt") },
  });
  const response = (id: string) => emit("message_end", { message: {
    role: "assistant", stopReason: "toolUse", content: [{ type: "toolCall", name: "eval", id }],
  } });

  try {
    mkdirSync(path.join(root, "lessons"));
    Object.assign(f.ctx, { cwd: root });
    installParentLessons({ on: (event: string, callback: Function) => hooks.set(event, callback) }, async () => packet,
      () => ({ binding, context: {} as any }));
    expect(await write("first")).toMatchObject({ block: true });
    await f.session.runEphemeralTurn(working);
    response("first");
    expect(await write("first")).toMatchObject({ block: true });
    expect(emit("context", { messages: [] }).messages.at(-1).content).toBe(packet);
    wire();
    response("retry");
    await f.session.runEphemeralTurn(working);
    expect(await write("first")).toMatchObject({ block: true });
    expect(await write("retry")).toBeUndefined();
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
