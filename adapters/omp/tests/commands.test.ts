import { expect, test } from "bun:test";
import { SessionManager } from "@oh-my-pi/pi-coding-agent/session/session-manager";
import athanor from "../index.ts";

const { SANDBOX_URL, SANDBOX_TOKEN, SANDBOX_MODE } = process.env;
if (!SANDBOX_URL || !SANDBOX_TOKEN || (SANDBOX_MODE !== "postgres" && SANDBOX_MODE !== "vault")) {
  throw new Error("Run under verify_doors.sh");
}

function harness() {
  const handlers = new Map<string, ((event: any, ctx: any) => any)[]>();
  const commands = new Map<string, { handler: (args: string, ctx: any) => any; getArgumentCompletions?: (typed: string) => any }>();
  const tools = new Map<string, (callId: string, raw: unknown, signal: AbortSignal | undefined, update: unknown, ctx: any) => Promise<any>>();
  const notices: { message: string; level: string }[] = [];
  const sessionManager = SessionManager.inMemory("/tmp");
  const ctx = {
    cwd: "/tmp",
    skills: [],
    agent: { kind: "main" as const },
    sessionManager,
    ui: {
      setStatus() {},
      notify(message: string, level = "info") {
        notices.push({ message, level });
      },
    },
  };
  const pi = {
    on(event: string, fn: any) {
      const list = handlers.get(event) ?? [];
      list.push(fn);
      handlers.set(event, list);
    },
    registerCommand(name: string, def: any) {
      commands.set(name, def);
    },
    registerTool(def: any) {
      tools.set(def.name, def.execute);
    },
    appendEntry(customType: string, data: unknown) {
      sessionManager.appendCustomEntry(customType, data);
    },
  };
  athanor(pi as any);

  async function fire(event: string, payload: any = {}) {
    let last: any;
    for (const fn of handlers.get(event) ?? []) {
      const result = await fn(payload, ctx);
      if (result !== undefined) last = result;
    }
    return last;
  }

  async function cmd(name: string, args = "") {
    const def = commands.get(name);
    if (!def) throw new Error(`Missing command /${name}`);
    const before = notices.length;
    await def.handler(args, ctx);
    expect(notices.length).toBeGreaterThan(before);
    expect(notices.at(-1)?.level).not.toBe("error");
  }

  return {
    notices,
    fire,
    cmd,
    commands,
    ctx,
    async call(name: string, raw: unknown) {
      const exec = tools.get(name);
      if (!exec) throw new Error(`Missing tool ${name}`);
      return (await exec("call-1", raw, undefined, undefined, ctx)).details;
    },
  };
}

test.skipIf(SANDBOX_MODE !== "postgres")("project completions, pins and work mode follow the live House and current session", async () => {
  const omp = harness();
  const project = "door-inlet";
  const complete = () => omp.commands.get("magus")?.getArgumentCompletions?.("door-in");
  const status = () => omp.call("active_project", { session_id: "not-our-session" });
  await omp.fire("session_start");
  try {
    expect(await complete()).not.toContainEqual(expect.objectContaining({ value: project }));
    await omp.call("remember", {
      kind: "lesson", family: "project", project, slug: "marks", title: "Watch the inlet", body: "Check the markers.",
    });
    expect(await complete()).toContainEqual(expect.objectContaining({ value: project }));
    await omp.cmd("bard");
    await omp.cmd("project", project);
    expect((await status()).active_project).toBe(project);
    await omp.commands.get("magus")!.handler("missing-project", omp.ctx);
    expect(omp.notices.at(-1)?.level).toBe("error");
    expect((await omp.call("recall_policy", {})).policy.requested_mode).toBe("conversation");
    await omp.cmd("magus");
    expect(omp.notices.at(-1)?.message).toContain(project);
    expect((await omp.call("recall_policy", {})).policy.requested_mode).toBe("work");
    const frame = await omp.fire("before_agent_start", { prompt: "Inspect the markers" });
    expect(frame.message.content).toContain("Watch the inlet");
    await omp.cmd("magus", "clear");
    expect((await status()).active_project).toBeNull();
    await omp.cmd("magus", project);
    await omp.cmd("project");
    expect(omp.notices.at(-1)?.message).toContain(project);
    await omp.cmd("project", "none");
    expect((await status()).active_project).toBeNull();
  } finally {
    await omp.cmd("warrior");
    await omp.fire("session_shutdown");
  }
});

test("recall mode RPG commands, /recall, /insula, and /spirit work cleanly", async () => {
  const omp = harness();
  await omp.fire("session_start");
  try {
    // Exercise each public shortcut from a different mode, including the two conversation aliases.
    const shortcuts = {
      magus: "work", bard: "conversation", paladin: "mixed",
      warlock: "conversation", rogue: "quiet", warrior: "auto",
    };
    for (const [word, expected] of Object.entries(shortcuts)) {
      await omp.cmd(word);
      expect(omp.notices.at(-1)?.message).toContain(expected);
      expect((await omp.call("recall_policy", {})).policy.requested_mode).toBe(expected);
      await omp.cmd("recall", "status");
      expect(omp.notices.at(-1)?.message).toBe(`Recall: ${expected}`);
    }

    await omp.cmd("recall", "mixed");
    expect(omp.notices.at(-1)?.message).toBe("Recall: mixed");
    await omp.cmd("recall", "bogus");
    expect(omp.notices.at(-1)).toMatchObject({ level: "warning" });
    expect(omp.notices.at(-1)?.message).toContain("Usage: /recall");

    await omp.call("remember", {
      kind: "memory", scope: { scope: "private" }, title: "Night watch", body: "The dusktern nests by the east pier.",
    });
    const context = async () => (await omp.fire("before_agent_start", { prompt: "dusktern" }))?.message?.content;
    expect(await context()).toContain("east pier");
    await omp.cmd("rogue");
    const quiet = await context();
    expect(quiet).toContain("Turn (Quiet)");
    expect(quiet).not.toContain("east pier");
    await omp.cmd("warrior");
    expect(await context()).toContain("east pier");

    // /insula surfaces Host mode and transition count.
    await omp.cmd("insula");
    expect(omp.notices.at(-1)?.message).toMatch(/^Insula \(study\): \d+ transitions/);
    expect(omp.notices.at(-1)?.message).toContain(`Host ${SANDBOX_MODE} (2 rooms)`);

    // /spirit status, detach, quiet hooks while detached, reattach to another room, invalid room refusal.
    await omp.cmd("spirit");
    expect(omp.notices.at(-1)?.message).toContain("Spirit: study (operator: reader · recall: auto");

    await omp.cmd("spirit", "off");
    expect(omp.notices.at(-1)?.message).toBe("Spirit: detached");
    await omp.cmd("spirit");
    expect(omp.notices.at(-1)?.message).toContain("Spirit: detached");

    const beforeDetachedHooks = omp.notices.length;
    expect(await omp.fire("before_agent_start", { prompt: "hello while detached" })).toBeUndefined();
    await omp.fire("agent_end", { willContinue: false, messages: [] });
    expect(omp.notices.length).toBe(beforeDetachedHooks);
    await expect(omp.call("room_state", {})).rejects.toThrow("detached");

    await omp.cmd("spirit", "garden");
    expect(omp.notices.at(-1)?.message).toBe("Spirit: attached to garden");
    const gardenState = await omp.call("room_state", {});
    expect(gardenState.state.room).toBe("garden");

    await omp.cmd("spirit", "BAD ROOM!");
    expect(omp.notices.at(-1)).toMatchObject({ level: "warning" });
    expect((await omp.call("room_state", {})).state.room).toBe("garden");

    await omp.cmd("spirit", "study");
    expect(omp.notices.at(-1)?.message).toBe("Spirit: attached to study");
  } finally {
    try {
      await omp.cmd("spirit", "study");
      await omp.cmd("warrior");
    } finally {
      await omp.fire("session_shutdown");
    }
  }
});
