import { afterAll, afterEach, beforeAll, expect, test } from "bun:test";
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
async function open(session: SessionManager, url: string) {
  const cwd = process.cwd();
  const { extensions, runtime, errors } = await loadExtensions([entry], cwd);
  expect(errors).toEqual([]);

  const auth = await AuthStorage.create(":memory:");
  const models = new ModelRegistry(auth, undefined, { ignoreLocalModelConfig: true, cacheDbPath: ":memory:" });
  runtime.appendEntry = session.appendCustomEntry.bind(session);
  const runner = new ExtensionRunner(extensions, runtime, cwd, session, models);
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
    session.appendMessage({
      role: "assistant", content, stopReason, timestamp: ++clock,
      api: "anthropic-messages", provider: "anthropic", model: "lighthouse",
      usage: {
        input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0,
        cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 },
      },
    });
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
