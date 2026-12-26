import { expect, test } from "bun:test";
import { SessionManager } from "@oh-my-pi/pi-coding-agent/session/session-manager";
import athanor from "../index.ts";
import { MODE_COMMANDS } from "../commands.ts";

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
    await def.handler(args, ctx);
  }

  return {
    commands,
    notices,
    fire,
    cmd,
    async call(name: string, raw: unknown) {
      const exec = tools.get(name);
      if (!exec) throw new Error(`Missing tool ${name}`);
      return (await exec("call-1", raw, undefined, undefined, ctx)).details;
    },
  };
}

test("recall mode RPG commands, /recall, /insula, and /spirit work cleanly", async () => {
  const omp = harness();
  await omp.fire("session_start");
  try {
    // All RPG mode shortcuts + /recall work and persist on the Host.
    for (const [word, expected] of Object.entries(MODE_COMMANDS)) {
      await omp.cmd(word);
      expect(omp.notices.at(-1)?.message).toBe(`${word}: Recall mode ${expected}`);
      await omp.cmd("recall", "status");
      expect(omp.notices.at(-1)?.message).toBe(`Recall: ${expected}`);
    }

    await omp.cmd("recall", "mixed");
    expect(omp.notices.at(-1)?.message).toBe("Recall: mixed");
    await omp.cmd("recall", "bogus");
    expect(omp.notices.at(-1)).toMatchObject({ level: "warning" });
    expect(omp.notices.at(-1)?.message).toContain("Usage: /recall");

    // /rogue sets quiet and suppresses automatic Recall hits while keeping the Quiet frame.
    await omp.cmd("rogue");
    const quietCtx = await omp.fire("before_agent_start", { prompt: "Tell me about the lighthouse" });
    expect(quietCtx?.message?.content).toContain("Turn (Quiet)");
    expect(quietCtx?.message?.content).not.toContain("guides boats");
    await omp.cmd("warrior");

    // /insula surfaces Host mode and transition count.
    await omp.cmd("insula");
    expect(omp.notices.at(-1)?.message).toMatch(/^Insula \(study\): \d+ transitions · Host (vault|postgres) \(\d+ rooms\)$/);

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
    } catch {}
    await omp.fire("session_shutdown");
  }
});
