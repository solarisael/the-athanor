import { afterAll, afterEach, beforeAll, expect, spyOn, test } from "bun:test";
import { resolve } from "node:path";
import { ModelRegistry } from "@oh-my-pi/pi-coding-agent/config/model-registry";
import { loadExtensions } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/loader";
import { ExtensionRunner } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/runner";
import { AuthStorage } from "@oh-my-pi/pi-coding-agent/session/auth-storage";
import { SessionManager } from "@oh-my-pi/pi-coding-agent/session/session-manager";
import { foldWindow } from "../orihon.ts";
import { fit, type Message } from "../transcript.ts";
import { parseTool } from "../../core/src/catalog.ts";

const entry = resolve(import.meta.dir, "../index.ts");
const { SANDBOX_TOKEN, SANDBOX_MODE, ATHANOR_URL, ATHANOR_ROOM } = process.env;

if (!SANDBOX_TOKEN || !ATHANOR_URL || !ATHANOR_ROOM) {
  throw new Error("Run the OMP archive proof through substrate/verify_doors.sh");
}

const { tail_units } = foldWindow;
// Nothing listens on port 1, so the connection is refused at once.
const unreachable = "http://127.0.0.1:1";
type AssistantMessage = Extract<Message, { role: "assistant" }>;

// OMP finds messages again by their timestamps, so give each one its own.
let clock = Date.now();

// The other adapter tests search and read the study, so these turns go to the garden.
beforeAll(() => { process.env.ATHANOR_ROOM = "garden"; });
afterAll(() => { process.env.ATHANOR_ROOM = ATHANOR_ROOM; });

afterEach(() => withOmp(newSession(), async omp => {
  await omp.command("off");
  expect(omp.notices.at(-1)).toBe("Orihon: off");
}));

function newSession() {
  return SessionManager.inMemory(process.cwd());
}

/** One OMP process over `session`, with the real extension, runner and Host. */
async function open(session: SessionManager, url: string, child?: string) {
  const cwd = process.cwd();
  const { extensions, runtime, errors } = await loadExtensions([entry], cwd);
  expect(errors).toEqual([]);

  const auth = await AuthStorage.create(":memory:");
  const models = new ModelRegistry(auth, undefined, { ignoreLocalModelConfig: true, cacheDbPath: ":memory:" });
  runtime.appendEntry = session.appendCustomEntry.bind(session);
  const agent = child ? { kind: "sub", name: "scout", id: child, depth: 1, parentId: "Main" } as const : undefined;
  const runner = new ExtensionRunner(extensions, runtime, cwd, session, models, undefined, undefined, undefined, undefined, agent);
  const notices: string[] = [];
  const ui = Object.assign(Object.create(runner.getUIContext()), {
    notify: (message: string) => { notices.push(message); },
  });

  runner.initialize(runtime, {
    getModel: () => undefined,
    isIdle: () => true,
    abort: () => {},
    hasPendingMessages: () => false,
    shutdown: () => {},
    getContextUsage: () => undefined,
    compact: async () => {},
    getSystemPrompt: () => [],
    getSkills: () => [],
    setSkillHidden: async () => {},
  }, undefined, ui, "tui");

  process.env.ATHANOR_URL = url;
  try {
    await runner.emit({ type: "session_start" });
  } finally {
    process.env.ATHANOR_URL = ATHANOR_URL;
  }

  // What OMP itself rebuilds from the saved session.
  const history = () => session.buildSessionContext().messages;

  function assistant(content: AssistantMessage["content"], stopReason: AssistantMessage["stopReason"]) {
    const message: AssistantMessage = {
      role: "assistant", content, stopReason, timestamp: ++clock,
      api: "anthropic-messages", provider: "anthropic", model: "lighthouse",
      usage: {
        input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0,
        cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 },
      },
    };
    session.appendMessage(message);
    return message;
  }

  return {
    notices,
    history,
    /** The messages that OMP would send to the provider now. */
    sent: () => runner.emitContext(history()),
    async command(args: string) {
      const command = extensions[0].commands.get("orihon");

      if (!command) throw new Error("Missing /orihon");

      await command.handler(args, runner.createCommandContext());
    },
    async use(name: string, input: Record<string, unknown>) {
      const tool = extensions[0].tools.get(name);

      if (!tool) throw new Error(`Missing OMP tool: ${name}`);

      return (await tool.definition.execute(crypto.randomUUID(), input, undefined, undefined, runner.createContext())).details;
    },
    async prompt(text: string) {
      const prepared = await runner.emitBeforeAgentStart(text, undefined, []);
      session.appendMessage({ role: "user", content: text, timestamp: ++clock });

      for (const message of prepared?.messages ?? []) {
        if (typeof message === "string") throw new Error("Expected a labelled custom message");

        session.appendCustomMessageEntry(message.customType, message.content, message.display, message.details, "user", ++clock);
      }
    },
    async assignment(text: string) {
      await runner.emitBeforeAgentStart(text, undefined, []);
      session.appendMessage({ role: "user", attribution: "agent", content: text, timestamp: ++clock });
    },
    async step(turnIndex: number, text: string) {
      const calls = [crypto.randomUUID(), crypto.randomUUID()].map(id => ({
        type: "toolCall" as const, id, name: "read", arguments: { path: `chart-${turnIndex}` },
      }));
      const message = assistant([{ type: "text", text: `Inspecting ${turnIndex}.` }, ...calls], "toolUse");
      const timestamp = ++clock;
      const toolResults = calls.map(({ id }, i): Extract<Message, { role: "toolResult" }> => ({
        role: "toolResult", toolCallId: id, toolName: "read", content: [{ type: "text", text: `${text} ${i}` }],
        isError: false, timestamp,
      }));
      for (const result of toolResults) session.appendMessage(result);
      await runner.emit({ type: "turn_end", turnIndex, message, toolResults });
    },
    /** A tool call with narration, and its result. */
    work(output: string) {
      const id = crypto.randomUUID();
      assistant([
        { type: "text", text: "Reading the chart first." },
        { type: "toolCall", id, name: "read", arguments: { path: "chart.txt" } },
      ], "toolUse");
      session.appendMessage({
        role: "toolResult", toolCallId: id, toolName: "read", content: [{ type: "text", text: output }],
        isError: false, timestamp: ++clock,
      });
    },
    async answer(text: string, stopReason: AssistantMessage["stopReason"] = "stop") {
      assistant([{ type: "text", text }], stopReason);
      await runner.emit({ type: "agent_end", messages: history() });
    },
    endRun: (willContinue = false) => runner.emit({ type: "agent_end", messages: history(), willContinue }),
    async close() {
      await runner.emit({ type: "session_shutdown" });
      auth.close();
    },
  };
}

type Omp = Awaited<ReturnType<typeof open>>;

async function withOmp(session: SessionManager, run: (omp: Omp) => Promise<void>, url = ATHANOR_URL!) {
  const omp = await open(session, url);

  try {
    await run(omp);
  } finally {
    await omp.close();
  }
}

async function archiveEnd(omp: Omp): Promise<number> {
  return (await omp.use("orihon", { mode: "range", start: 0, limit: 1 })).end;
}

function typed(messages: Message[]): string[] {
  return messages.flatMap(message =>
    message.role === "user" && !message.synthetic && typeof message.content === "string" ? message.content : []);
}

/** The folded opening that the extension puts before OMP's own messages. */
function opening([first]: Message[]): string | undefined {
  if (first?.role !== "user" || !first.synthetic || typeof first.content === "string") return undefined;

  return first.content.map(block => block.type === "text" ? block.text : "").join("");
}

async function child(name: string, book?: string, session = newSession(), url = ATHANOR_URL!) {
  const saved = process.env.ATHANOR_TASK_BOOK_ID;
  if (book) process.env.ATHANOR_TASK_BOOK_ID = book;
  else delete process.env.ATHANOR_TASK_BOOK_ID;
  try {
    return await open(session, url, name);
  } finally {
    if (saved === undefined) delete process.env.ATHANOR_TASK_BOOK_ID;
    else process.env.ATHANOR_TASK_BOOK_ID = saved;
  }
}

function checkPairs(sent: Message[]) {
  const calls = sent.flatMap(message => message.role === "assistant"
    ? message.content.flatMap(block => block.type === "toolCall" ? [block.id] : [])
    : []);
  const results = sent.flatMap(message => message.role === "toolResult" ? [message.toolCallId] : []);
  expect(results).toEqual(calls);
  return calls.length;
}

test.if(SANDBOX_MODE === "postgres")("task capture sleeps until turn 20, then folds complete batches during a run", async () => {
  const spy = spyOn(WebSocket.prototype, "send");
  const session = newSession();
  const book_id = `task-${session.getSessionId()}`;
  const a = await child("Starboard", undefined, session);
  const b = await child("Port");
  try {
    await a.assignment("Find the outer buoy.");
    await b.assignment("Find the inner buoy.");
    for (let i = 0; i < 19; i++) await a.step(i, `depth ${i === 3 ? "xylophone42f9b1" : i}`);
    expect(await a.sent()).toEqual(a.history());
    await b.endRun();
    const commands = spy.mock.calls.flatMap(([data]) => typeof data === "string" ? [JSON.parse(data).command] : []);
    expect(commands.some(cmd => cmd.type === "prepare_context")).toBe(true);
    expect(commands.filter(cmd => cmd.type === "research")).toHaveLength(0);
    const parent = await archiveEnd(a);
    await a.step(19, "shoal");
    const first = await a.sent();
    expect(opening(first)).toContain(`book_id "${book_id}"`);
    expect(typed(first)).toEqual(["Find the outer buoy."]);
    expect(checkPairs(first)).toBe(24);
    for (let i = 20; i < 40; i++) {
      await a.step(i, `starboard ${i}`);
      if (i === 22) expect(opening(await a.sent())).toBe(opening(first));
    }
    const sent = await a.sent();
    expect(typed(sent)).toEqual(["Find the outer buoy."]);
    expect(checkPairs(sent)).toBe(16);
    expect(opening(sent)).not.toBe(opening(first));
    expect((await a.use("orihon", { mode: "search", book_id, query: "xylophone42f9b1" })).entries[0].seq).toBe(3);
    const original = await a.use("orihon", { mode: "unfold", book_id, level: 0, first: 3 });
    expect(original.entries[0].text).toContain("xylophone42f9b1");
    expect(original.entries[0].text).toContain("chart-3");
    expect((await a.use("orihon", { mode: "range", book_id, start: 0, limit: 1 })).entries[0].text).toContain("Find the outer buoy.");
    expect(await b.sent()).toEqual(b.history());
    for (let i = 0; i < 20; i++) await b.step(i, `port ${i}`);
    expect(opening(await b.sent())).not.toContain(book_id);
    expect(opening(await b.sent())).not.toContain("outer buoy");
    await a.endRun();
    await b.endRun();
    await withOmp(newSession(), async main => {
      expect(await archiveEnd(main)).toBe(parent);
    });
    expect(await archiveEnd(a)).toBe(40);
    expect((await a.use("orihon", { mode: "range", book_id, start: 0, limit: 1 })).end).toBe(40);
  } finally {
    spy.mockRestore();
    await a.close();
    await b.close();
  }
}, 30_000);

test("a child's unqualified tools keep room reads until capture, but never write the parent", async () => {
  await withOmp(newSession(), async main => {
    await main.command("fold");
    const first = await archiveEnd(main);
    await main.use("orihon_record", { text: "Room navigation chart." });
    const sub = await child("Navigator");
    try {
      expect(await archiveEnd(sub)).toBe(first + 1);
      expect((await sub.use("orihon_fold_view", foldWindow)).end).toBe(first + 1);
      if (SANDBOX_MODE === "vault") {
        await expect(sub.use("orihon_record", { text: "Navigator notes." })).rejects.toThrow("postgres_required");
        expect(await archiveEnd(sub)).toBe(first + 1);
      } else {
        const book_id = `handoff-${crypto.randomUUID()}`;
        await sub.use("orihon_record", { text: "Explicit handoff.", book_id });
        expect(await archiveEnd(sub)).toBe(first + 1);
        await sub.use("orihon_record", { text: "Navigator notes." });
        const own = await sub.use("orihon", { mode: "range", start: 0 });
        expect(own.entries).toEqual([{ kind: "unit", seq: 0, text: "Navigator notes." }]);
        expect((await sub.use("orihon_fold_view", foldWindow)).tail).toEqual(own.entries);
        expect((await sub.use("orihon", { mode: "range", start: 0, book_id })).entries[0].text).toBe("Explicit handoff.");
        const resumed = await child("Successor", book_id);
        try {
          expect((await resumed.use("orihon_fold_view", foldWindow)).tail[0].text).toBe("Explicit handoff.");
          expect(opening(await resumed.sent())).toContain("Explicit handoff.");
        } finally {
          await resumed.close();
        }
      }
      expect(await archiveEnd(main)).toBe(first + 1);
    } finally {
      await sub.close();
    }
  });
});

test.if(SANDBOX_MODE === "postgres")("a book resumed by name keeps even a short run for its successor", async () => {
  const book_id = `relay-${crypto.randomUUID()}`;
  const first = await child("First", book_id);
  try {
    await first.assignment("Chart the reef.");
    for (let i = 0; i < 3; i++) await first.step(i, `reef ${i}`);
    expect(await first.sent()).toEqual(first.history());
    await first.endRun();
  } finally {
    await first.close();
  }

  const second = await child("Second", book_id);
  try {
    const seen = opening(await second.sent());
    expect(seen).toContain("Chart the reef.");
    expect(seen).toContain("reef 2");
    await second.assignment("Finish the chart.");
    await second.step(0, "lagoon");
    await second.endRun();
    expect((await second.use("orihon", { mode: "range", book_id, start: 0 })).end).toBe(4);
  } finally {
    await second.close();
  }
});

test.if(SANDBOX_MODE === "postgres")("one child claims a resume ID and an outage cannot move turns to another book", async () => {
  const book_id = `resume-${crypto.randomUUID()}`;
  const session = newSession();
  const offline = await child("Pilot", book_id, session, unreachable);
  try {
    await offline.assignment("Check the old channel.");
    for (let i = 0; i < 20; i++) await offline.step(i, `missed ${i}`);
    expect(await offline.sent()).toEqual(offline.history());
    expect(session.getEntries().at(-1)).toMatchObject({
      type: "custom", customType: "athanor.turn", data: { bookId: book_id, pendingFrom: expect.any(String) },
    });
  } finally {
    await offline.close();
  }
  const otherId = `different-${crypto.randomUUID()}`;
  const other = await child("Different", otherId, session);
  try {
    expect((await other.use("orihon", { mode: "range", book_id: otherId, start: 0 })).end).toBe(0);
    expect(await other.sent()).toEqual(other.history());
  } finally {
    await other.close();
  }

  const same = newSession();
  const lost = await child("Signal", book_id, same, unreachable);
  try {
    await lost.assignment("Signal the lighthouse.");
    for (let i = 0; i < 20; i++) await lost.step(i, `lighthouse ${i}`);
  } finally {
    await lost.close();
  }
  const owner = await child("Signal", book_id, same);
  const sibling = await child("Buoy", book_id);
  try {
    const page = await owner.use("orihon", { mode: "range", book_id, start: 0 });
    expect(page.end).toBe(20);
    for (const { seq, text } of page.entries) expect(text).toContain(`lighthouse ${seq} 0`);
    expect(opening(await owner.sent())).toContain(book_id);
    await sibling.assignment("Independent job.");
    for (let i = 0; i < 20; i++) await sibling.step(i, `independent ${i}`);
    expect(opening(await sibling.sent())).not.toContain(book_id);
    expect(opening(await sibling.sent())).not.toContain("lighthouse");
    expect((await owner.use("orihon", { mode: "range", book_id, start: 0 })).end).toBe(20);
  } finally {
    await owner.close();
    await sibling.close();
  }
  const successor = await child("Relief", book_id);
  try {
    expect(opening(await successor.sent())).toContain("lighthouse");
  } finally {
    await successor.close();
  }
}, 30_000);

test("offline backlogs keep the newest exchanges inside the wire budget including separators", () => {
  const backlog = [...Array<string>(40_000).fill("older message"), "recent", "newest"];
  expect(fit(backlog, 14, "\n\n")).toEqual(["recent", "newest"]);
  expect(fit(backlog, 3)).toEqual(["new"]);
  expect(fit(backlog, 0)).toEqual([]);
  const text = fit(backlog, 65_536, "\n\n").join("\n\n");
  expect(text).toEndWith("recent\n\nnewest");
  expect(parseTool("orihon_record", { text })).toMatchObject({ text });
});

test("a finished run archives the typed prompts and the answer, but no tool output, narration or failed run", async () => {
  await withOmp(newSession(), async omp => {
    await omp.command("log");
    const start = await archiveEnd(omp);

    await omp.prompt(`Moor the skiff beside ${SANDBOX_TOKEN}\u001b`);
    omp.work("The chart shows kelp.");
    await omp.endRun(true);
    expect(await archiveEnd(omp)).toBe(start);
    await omp.prompt("Use the north berth.");
    await omp.answer("The skiff is moored north.");

    await omp.prompt("Paint the hull.");
    await omp.answer("Half of it is", "aborted");

    const { entries, end } = await omp.use("orihon", { mode: "range", start, limit: 5 });
    expect(end).toBe(start + 1);
    expect(entries).toEqual([{
      kind: "unit", seq: start,
      text: "User: Moor the skiff beside [redacted]\ufffd\n\nUser: Use the north berth.\n\nAssistant: The skiff is moored north.",
    }]);
    // The client also redacts replies. Only a search shows whether the archive itself holds the token.
    expect((await omp.use("orihon", { mode: "search", query: SANDBOX_TOKEN, limit: 1 })).entries).toEqual([]);
  });
});

test("a turn that the Host missed is archived with the next one", async () => {
  const session = newSession();
  let start = 0;

  await withOmp(session, async omp => {
    await omp.command("log");
    start = await archiveEnd(omp);
  });
  await withOmp(session, async omp => {
    await omp.prompt("Where is the pilot?");
    await omp.answer("At the breakwater.");
  }, unreachable);
  await withOmp(session, async omp => {
    await omp.prompt("Call her in.");
    await omp.answer("She is on her way.");

    const { entries } = await omp.use("orihon", { mode: "range", start, limit: 5 });
    expect(entries.map(({ text }: { text: string }) => text)).toEqual([
      "User: Where is the pilot?\n\nAssistant: At the breakwater.\n\nUser: Call her in.\n\nAssistant: She is on her way.",
    ]);
  });
});

test("fold mode replaces archived turns with their folds and keeps every other turn whole", async () => {
  const session = newSession();
  // `seq` is where the archive holds the turn. A turn without it must stay in the prompt for good.
  const turns: { prompt: string; seq?: number }[] = [];
  const openings = new Map<number, Set<string | undefined>>();

  async function check(omp: Omp) {
    const sent = await omp.sent();
    const { cut, prefix } = await omp.use("orihon_fold_view", foldWindow);
    const calls = sent.flatMap(message => message.role === "assistant"
      ? message.content.flatMap(block => block.type === "toolCall" ? block.id : [])
      : []);
    const results = sent.flatMap(message => message.role === "toolResult" ? message.toolCallId : []);
    const kept = turns.filter(({ seq }) => seq === undefined || seq >= cut).map(({ prompt }) => prompt);

    expect(typed(sent)).toEqual(kept);
    expect(sent.filter(({ role }) => role === "custom")).toHaveLength(kept.length);
    expect(results).toEqual(calls);
    if (cut) expect(opening(sent)).toContain(prefix.trimEnd());

    openings.set(cut, (openings.get(cut) ?? new Set()).add(opening(sent)));
  }

  await withOmp(session, async omp => {
    await omp.command("fold");
    let seq = await archiveEnd(omp);

    for (let n = 0; n < 3 * tail_units + 2; n++) {
      const turn: (typeof turns)[number] = { prompt: `Inspect berth ${n}.` };
      turns.push(turn);
      await omp.prompt(turn.prompt);
      omp.work("Depth and swell. ".repeat(100));
      await check(omp);

      if (n === 1) {
        // The archive holds only the start of this answer.
        await omp.answer("The berth is sound. ".repeat(4_000));
        expect(omp.notices.some(notice => notice.includes("shortened"))).toBe(true);
        seq++;
      } else if (n === 3) {
        await omp.answer("The inspection was", "aborted");
      } else {
        await omp.answer(`Berth ${n} is sound.`);
        turn.seq = seq++;
      }
    }

    expect(await archiveEnd(omp)).toBe(seq);
  });

  // The opening may change only when the cut moves. Anything else would empty the provider's prompt cache.
  expect(openings.size).toBeGreaterThanOrEqual(3);
  for (const variants of openings.values()) expect(variants.size).toBe(1);

  turns.push({ prompt: "Is the harbour open?" });
  await withOmp(session, async omp => {
    await omp.prompt("Is the harbour open?");
    expect(typed(await omp.sent())).toEqual(turns.map(({ prompt }) => prompt));
  }, unreachable);

  turns.push({ prompt: "And now?" });
  await withOmp(session, async omp => {
    await omp.prompt("And now?");
    const sent = await omp.sent();
    const { cut } = await omp.use("orihon_fold_view", foldWindow);

    expect(typed(sent)).toEqual(turns.filter(({ seq }) => seq === undefined || seq >= cut).map(({ prompt }) => prompt));
    expect(sent.length).toBeLessThan(omp.history().length);

    await omp.command("log");
    expect(typed(await omp.sent())).toEqual(turns.map(({ prompt }) => prompt));
  });
}, 60_000);

test("/orihon accepts the current mode, refuses unknown ones, and a new OMP process recovers the mode", async () => {
  await withOmp(newSession(), async omp => {
    await omp.command("log");
    await omp.command("log");
    await omp.command("");
    expect(omp.notices).toEqual(["Orihon: log", "Orihon: log", "Orihon: log"]);

    await omp.command("loud");
    expect(omp.notices.at(-1)).toContain("Usage: /orihon");
  });

  const session = newSession();
  await withOmp(session, async omp => {
    await omp.endRun();
    expect(session.getEntries().at(-1)).toMatchObject({ customType: "athanor.turn", data: { orihon: "log" } });
  });
});

test.if(SANDBOX_MODE === "postgres")("a finished answer is checked against lessons about prose", async () => {
  const title = "Ring the harbour bell twice";

  await withOmp(newSession(), async omp => {
    const { id } = await omp.use("remember", {
      kind: "lesson", family: "coding", slug: "omp-prose-bell", title, body: "One ring means fog.",
    });
    await omp.use("update_lesson", {
      target: { family: "coding", id: Number(id), expected_title: title },
      patch: { trigger: { condition: ["\\bdoor_prose_bell\\b"], urgency: "block", trigger_scope: ["text"] } },
    });

    await omp.prompt("Ring it.");
    await omp.answer("I rang door_prose_bell once.");
    expect(omp.notices.some(notice => notice.includes(title))).toBe(true);
  });
});
