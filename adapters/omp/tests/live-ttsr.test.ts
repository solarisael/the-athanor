import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import { join, resolve } from "node:path";
import { ModelRegistry } from "@oh-my-pi/pi-coding-agent/config/model-registry";
import { loadExtensions } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/loader";
import { ExtensionRunner } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/runner";
import type { ExtensionAgentIdentity } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import { loadSkillsFromDir, type Skill } from "@oh-my-pi/pi-coding-agent/extensibility/skills";
import { normalizeToolEventInput } from "@oh-my-pi/pi-coding-agent/extensibility/tool-event-input";
import { AuthStorage } from "@oh-my-pi/pi-coding-agent/session/auth-storage";
import { SessionManager } from "@oh-my-pi/pi-coding-agent/session/session-manager";
import { proveLessonTurns } from "./lesson-turns.ts";

const entry = resolve(import.meta.dir, "../index.ts");
const { SANDBOX_DIR, SANDBOX_MODE } = process.env;

if (!SANDBOX_DIR || (SANDBOX_MODE !== "postgres" && SANDBOX_MODE !== "vault")) {
  throw new Error("Run the live lesson proof through substrate/verify_doors.sh");
}

// OMP runs in the reef. Most edits land in the shoal, a separate repository.
const reef = join(SANDBOX_DIR, "live-ttsr/door-reef");
const shoal = join(SANDBOX_DIR, "live-ttsr/door-shoal");
const depth = join(shoal, "shaders/depth.wgsl");
const clean = "  return depth;";
const violation = "  discard;";

beforeAll(async () => {
  for (const repository of [reef, shoal]) execFileSync("git", ["init", "-qb", "main", repository]);
  await Bun.write(depth, `fn fade(depth: f32) -> f32 {\n${clean}\n}\n`);
});

/** One OMP session with the real extension and Host. */
async function open(cwd: string, skills: Skill[] = []) {
  const { extensions, runtime, errors } = await loadExtensions([entry], cwd);
  expect(errors).toEqual([]);

  const auth = await AuthStorage.create(":memory:");
  const models = new ModelRegistry(auth, undefined, { ignoreLocalModelConfig: true, cacheDbPath: ":memory:" });
  const session = SessionManager.inMemory(cwd);
  runtime.appendEntry = session.appendCustomEntry.bind(session);
  const hidden = new Set<string>();
  const create = (agent?: ExtensionAgentIdentity) =>
    new ExtensionRunner(extensions, runtime, cwd, session, models, undefined, undefined, undefined, undefined, agent);
  const runner = create();
  const notices: { message: string; level: string }[] = [];
  const ui = Object.assign(Object.create(runner.getUIContext()), {
    notify: (message: string, level = "info") => { notices.push({ message, level }); },
  });

  const initialize = (actor: ExtensionRunner) => actor.initialize(runtime, {
    getModel: () => undefined,
    isIdle: () => true,
    abort: () => {},
    hasPendingMessages: () => false,
    shutdown: () => {},
    getContextUsage: () => undefined,
    compact: async () => {},
    getSystemPrompt: () => [],
    getSkills: () => skills,
    setSkillHidden: async (name, hide) => { if (hide) hidden.add(name); else hidden.delete(name); },
  }, undefined, ui, "tui");
  initialize(runner);
  await runner.emit({ type: "session_start" });

  return {
    notices, hidden, runner,
    kitten(id: string) {
      const actor = create({ kind: "sub", id, name: "worker-alpha", depth: 0, parentId: "Main" });
      initialize(actor);
      return actor;
    },
    sessionId: session.getSessionId(),
    /** Emit the event that OMP derives from these raw arguments. The runner blocks when a hook throws. */
    call: (toolName: string, input: Record<string, unknown>) => runner.emitToolCall({
      type: "tool_call", toolCallId: crypto.randomUUID(), toolName, input: normalizeToolEventInput(toolName, input),
    }),
    async use(name: string, input: Record<string, unknown>) {
      const tool = extensions[0].tools.get(name);

      if (!tool) throw new Error(`Missing OMP tool: ${name}`);

      return (await tool.definition.execute(crypto.randomUUID(), input, undefined, undefined, runner.createContext())).details;
    },
    async close() {
      await runner.emit({ type: "session_shutdown" });
      auth.close();
    },
  };
}

test("an unreachable Host warns about unchecked lessons without blocking an edit", async () => {
  const url = process.env.ATHANOR_URL;
  // Nothing listens on port 1, so the connection is refused at once.
  process.env.ATHANOR_URL = "http://127.0.0.1:1";

  try {
    const omp = await open(reef);

    try {
      const before = omp.notices.length;
      expect(await omp.call("edit", { path: depth, old_string: clean, new_string: violation })).toBeUndefined();
      expect(omp.notices.slice(before)).toContainEqual({
        level: "warning", message: expect.stringContaining("lessons unavailable"),
      });
    } finally {
      await omp.close();
    }
  } finally {
    process.env.ATHANOR_URL = url;
  }
});

describe.if(SANDBOX_MODE === "vault")("a Vault House", () => {
  test("refuses lesson evaluation without blocking tools or ending the session", async () => {
    const omp = await open(reef);

    try {
      await expect(omp.use("lessons_evaluate", {
        session_id: omp.sessionId, project: "door-shoal",
        surfaces: [{ surface: "tool", name: "edit", path: depth, text: violation }],
      })).rejects.toThrow("postgres_required");

      expect(await omp.call("edit", { path: depth, old_string: clean, new_string: violation })).toBeUndefined();
      expect(await omp.call("write", { path: depth, content: violation })).toBeUndefined();
      expect(await omp.call("bash", { command: `cd ${shoal} && git status` })).toBeUndefined();
      expect(omp.notices.some(({ message }) => message.includes("lessons unavailable"))).toBe(false);
      expect(await omp.use("recall", { query: "lighthouse" })).toMatchObject({ type: "recall" });
    } finally {
      await omp.close();
    }
  });
});

// substrate/door-proof.sh checks the exact firing events that these tests leave behind.
describe.if(SANDBOX_MODE === "postgres")("armed lessons", () => {
  const foamLesson = {
    family: "project", project: "door-shoal", slug: "live-ttsr-foam",
    title: "Count the foam passes", rule: "Use a single pass.", body: "Every pass resolves the whole target.",
  };
  const shoalLesson = {
    family: "project", project: "door-shoal", slug: "live-ttsr-shoal",
    title: "Keep the shoal depth pass whole", rule: "Keep all fragments.", body: "Fade the fragment instead of dropping it.",
  };
  const reefLesson = {
    family: "project", project: "door-reef", slug: "live-ttsr-reef",
    title: "Reef shaders keep every fragment", body: "The reef has no early exit.",
  };
  const lanternLesson = {
    family: "coding", slug: "live-ttsr-lantern",
    title: "Read the lantern through its uniform", body: "The raw value has no exposure.",
  };
  let omp: Awaited<ReturnType<typeof open>>;
  let shoalId: number;

  async function arm(
    lesson: { family: string; title: string }, condition: string, urgency: "block" | "remind", tools: string[],
  ): Promise<number> {
    const id = Number((await omp.use("remember", { kind: "lesson", ...lesson })).id);
    await omp.use("update_lesson", {
      target: { family: lesson.family, id, expected_title: lesson.title },
      patch: {
        trigger: {
          condition: [condition], urgency, repeat_cooldown_secs: 3_600,
          trigger_scope: tools.map(tool => ({ named_tool_path: { tool, glob: "**/*.wgsl" } })),
        },
      },
    });

    return id;
  }

  beforeAll(async () => {
    omp = await open(reef);
    // The Host returns fires by lesson id, so the reminder comes before the block.
    await arm(foamLesson, "\\bfoam_passes\\b", "remind", ["edit", "write"]);
    shoalId = await arm(shoalLesson, "\\bdiscard\\s*;", "block", ["edit"]);
    await arm(reefLesson, "\\bdiscard\\s*;", "block", ["edit"]);
    // This lesson applies to every project. Its pattern keeps it away from the other door tests.
    await arm(lanternLesson, "\\bdoor_lantern_raw\\b", "block", ["write"]);
  });

  afterAll(() => omp.close());

  test("main and two kittens share a session but count their own completed turns", async () => {
    const group = await open(reef);
    try {
      await proveLessonTurns(group, shoal, join(SANDBOX_DIR, "live-ttsr-turns"));
    } finally {
      await group.close();
    }
  });

  test("an edit is blocked by the lesson of the repository it touches, not the one OMP runs in", async () => {
    // Hashline is OMP's default edit format.
    const result = await omp.call("edit", { input: `[${depth}#A1B2]\nPUT 2.=2:\n+${violation}` });

    expect(result?.block).toBe(true);
    expect(result?.reason).toContain(shoalLesson.title);
    expect(result?.reason).toContain(shoalLesson.body);
    expect(result?.reason).toMatch(new RegExp(`\\b${shoalId}\\b`));
    expect(result?.reason).not.toContain(reefLesson.title);
  });

  test("OMP hides only opt-in skills and delivers safe hints once per agent on real Host contacts", async () => {
    const dir = join(reef, "skills");
    for (const [name, selector] of [
      ["tide", "extensions: [.sql]"], ["port", "projects: [door-shoal]"], ["trial", "stages: [prove]"],
      ["compass", "commands: [cargo fmt]"], ["chart", "specialties: [design]"], ["launch", "stages: [ship]"], ["plain", ""],
    ]) {
      await Bun.write(join(dir, name, "SKILL.md"), `---\nname: ${name}\ndescription: Private description\n${selector}\n---\nSecret prose.`);
    }
    const { skills } = await loadSkillsFromDir({ dir, source: "custom:user" });
    const advisor: ExtensionAgentIdentity = { kind: "sub", id: "watch", name: "worker-alpha", depth: 0, parentId: "Main" };
    await Bun.write(join(reef, ".omp/agents/worker-alpha.md"),
      "---\nname: worker-alpha\ndescription: Private description\nspecialty: design\nstage: ship\n---\nSecret prose.");
    const { runner, hidden, close } = await open(reef, skills);

    async function contact(toolName: string, input: Record<string, unknown>, actor?: ExtensionAgentIdentity) {
      const call = { toolName, input, toolCallId: crypto.randomUUID() };
      expect(await runner.emitToolCall({ type: "tool_call", ...call }, undefined, actor)).toBeUndefined();
      const result = await runner.emitToolResult({
        type: "tool_result", ...call, content: [{ type: "text", text: "ok" }], isError: false, details: undefined,
      }, actor);
      expect(result?.additionalContext).toBeUndefined();
      return result?.content?.flatMap(chunk => chunk.type === "text" ? chunk.text : []).join("\n");
    }

    try {
      expect(skills.some(skill => skill.name === "plain")).toBe(true);
      expect(hidden).toEqual(new Set(["tide", "port", "trial", "compass", "chart", "launch"]));
      const path = "ssh://tower/work/door-shoal/harbour.sql:5-7";
      const first = await contact("read", { path });
      expect(first).toContain("read skill://tide");
      expect(first).not.toContain("read skill://port");
      expect(await contact("read", { path: depth })).toContain("read skill://port");
      expect(first).not.toMatch(/description|prose|compass|chart|trial|launch/i);
      expect(await contact("read", { path })).toBeUndefined();
      expect(await contact("browser_snapshot", {})).toContain("read skill://trial");
      expect(await contact("bash", { command: "ssh tower 'cd /work/door-shoal && cargo fmt'" })).toContain("read skill://compass");
      const sub = await contact("read", { path }, advisor);
      expect(sub).toContain("read skill://tide");
      expect(sub).toContain("read skill://chart");
      expect(sub).toContain("read skill://launch");
      expect(sub).not.toMatch(/description|prose/i);
      expect(await contact("read", { path }, advisor)).toBeUndefined();
    } finally {
      await close();
    }
  });

  for (const toolName of ["edit", "write", "ast_edit"]) {
    test(`${toolName} suggests live projects only once to an unassigned primary outside Quiet`, async () => {
      const { runner, use, close } = await open(reef);
      const path = "ssh://tower/home/door-reef/door-shoal/file.txt";
      async function contact(name: string, actor?: ExtensionAgentIdentity) {
        const input = { path, paths: [path], content: "text", new_string: "text", ops: [{ out: "text" }] };
        const call = { toolName: name, input, toolCallId: crypto.randomUUID() };
        expect(await runner.emitToolCall({ type: "tool_call", ...call }, undefined, actor)).toBeUndefined();
        const result = await runner.emitToolResult({
          type: "tool_result", ...call, content: [], isError: false, details: undefined,
        }, actor);
        return JSON.stringify(result?.content ?? []);
      }
      const cue = "No active project set";
      try {
        expect(await contact("read")).not.toContain(cue);
        expect(await contact(toolName, { kind: "sub", id: "A", name: "worker", depth: 1 })).not.toContain(cue);
        await use("set_active_project", { project: "door-reef" });
        expect(await contact(toolName)).not.toContain(cue);
        await use("set_active_project", { project: null });
        await use("set_recall_policy", { mode: "quiet" });
        expect(await contact(toolName)).not.toContain(cue);
        await use("set_recall_policy", { mode: "auto" });
        const first = await contact(toolName);
        expect(first).toContain(cue);
        expect(first).toContain("door-reef");
        expect(first).toContain("door-shoal");
        await runner.emit({ type: "session_switch", reason: "resume", previousSessionFile: undefined });
        expect(await contact(toolName)).not.toContain(cue);
      } finally {
        await use("set_recall_policy", { mode: "auto" });
        await close();
      }
    });
  }

  test("a relative path belongs to the repository OMP runs in", async () => {
    const result = await omp.call("edit", { path: "reef.wgsl", old_string: clean, new_string: violation });

    expect(result?.block).toBe(true);
    expect(result?.reason).toContain(reefLesson.title);
    expect(result?.reason).not.toContain(shoalLesson.title);
  });

  test("a violation stays blocked inside its cooldown, while its repair and other file types pass", async () => {
    const edit = (path: string, old_string: string, new_string: string) => omp.call("edit", { path, old_string, new_string });
    const blocked = { block: true, reason: expect.stringContaining(shoalLesson.title) };

    expect(await edit(depth, clean, violation)).toMatchObject(blocked);
    expect(await edit(depth, clean, violation)).toMatchObject(blocked);
    expect(await edit(depth, violation, clean)).toBeUndefined();
    expect(await edit(join(shoal, "shaders/notes.md"), clean, violation)).toBeUndefined();
  });

  test("a coding lesson without a project blocks a matching write", async () => {
    const write = (content: string) => omp.call("write", { path: join(shoal, "shaders/lantern.wgsl"), content });

    expect(await write("let glow = door_lantern_raw;")).toMatchObject({
      block: true, reason: expect.stringContaining(lanternLesson.title),
    });
    expect(await write("let glow = lantern.exposed;")).toBeUndefined();
  });

  test("a reminder never blocks and shows once inside its cooldown", async () => {
    // The parent directory does not exist yet. The project still comes from the repository above it.
    const foam = { path: join(shoal, "shaders/new/foam.wgsl"), content: "let foam_passes = 2;" };
    const reminders = () => omp.notices.filter(({ message }) => message.includes(foamLesson.title));

    expect(await omp.call("write", foam)).toBeUndefined();
    expect(reminders()).toHaveLength(1);
    expect(reminders()[0].message).toContain(`${foamLesson.title} — ${foamLesson.rule}`);
    expect(reminders()[0].message).not.toContain(foamLesson.body);
    expect(reminders()[0].message).not.toContain("Matched:");
    expect(await omp.call("write", foam)).toBeUndefined();
    expect(reminders()).toHaveLength(1);
  });

  test("a reminder that fires first in a later session does not hide a block", async () => {
    const later = await open(reef);

    try {
      await Bun.write(join(SANDBOX_DIR, "live-ttsr-sessions"), `${omp.sessionId}\n${later.sessionId}\n`);
      expect(await later.call("edit", {
        path: depth, old_string: clean, new_string: `  let foam_passes = 2;\n${violation}`,
      })).toMatchObject({ block: true, reason: expect.stringContaining(shoalLesson.title) });
    } finally {
      await later.close();
    }
  });
});
