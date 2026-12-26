import { expect, test } from "bun:test";
import { resolve } from "node:path";
import { ModelRegistry } from "@oh-my-pi/pi-coding-agent/config/model-registry";
import { loadExtensions } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/loader";
import { ExtensionRunner } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/runner";
import type { ExtensionAgentIdentity } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import { AuthStorage } from "@oh-my-pi/pi-coding-agent/session/auth-storage";
import { SessionManager } from "@oh-my-pi/pi-coding-agent/session/session-manager";
import { catalog } from "../../core/src/catalog.ts";

const entry = resolve(import.meta.dir, "../index.ts");

const { SANDBOX_DIR, SANDBOX_URL, SANDBOX_TOKEN, SANDBOX_MODE, ATHANOR_URL, ATHANOR_TOKEN } = process.env;

if (!SANDBOX_DIR || !SANDBOX_URL || !SANDBOX_TOKEN || ATHANOR_URL !== SANDBOX_URL || ATHANOR_TOKEN !== SANDBOX_TOKEN) {
  throw new Error("Run the OMP integration through substrate/verify_doors.sh");
}

async function open(cwd: string, agent?: ExtensionAgentIdentity) {
  const { extensions, runtime, errors } = await loadExtensions([entry], cwd);
  expect(errors).toEqual([]);
  const { tools, commands } = extensions[0];
  expect([...tools.keys()].sort()).toEqual(catalog.filter(t => t.surfaces.omp).map(t => t.name).sort());

  const auth = await AuthStorage.create(":memory:");
  const models = new ModelRegistry(auth, undefined, { ignoreLocalModelConfig: true, cacheDbPath: ":memory:" });
  const session = SessionManager.inMemory(cwd);
  runtime.appendEntry = session.appendCustomEntry.bind(session);
  const runner = new ExtensionRunner(extensions, runtime, cwd, session, models, undefined, undefined, undefined, undefined, agent);

  async function invoke(toolName: string, input: Record<string, unknown>) {
    const tool = tools.get(toolName);

    if (!tool) throw new Error(`Missing OMP tool: ${toolName}`);

    const toolCallId = crypto.randomUUID();
    await runner.emitToolCall({ type: "tool_call", toolCallId, toolName, input });

    return tool.definition.execute(toolCallId, input, undefined, undefined, runner.createContext());
  }

  return { runner, session, auth, commands, invoke };
}

test("only subagents wake with their definition's role and working project's lessons instead of personal Recall", async () => {
  const cwd = resolve(SANDBOX_DIR, "context-worktree");
  await Bun.write(resolve(cwd, ".athanor-project"), "door-harbour\n");

  async function wake(agent?: ExtensionAgentIdentity) {
    const { runner, auth, invoke } = await open(cwd, agent);

    try {
      await runner.emit({ type: "session_start" });
      if (!agent) {
        await invoke("remember", {
          kind: "memory", scope: { scope: "private" }, title: "Frostpetrel", body: "frostpetrel private logbook",
        });
        if (SANDBOX_MODE === "postgres") {
          await invoke("remember", {
            kind: "lesson", family: "coding", slug: "door-scout", tags: ["familiar-role:scout"],
            title: "Survey the shore", body: "Survey the shore before landing.",
          });
          await invoke("remember", {
            kind: "lesson", family: "project", project: "door-harbour", slug: "door-harbour-marker",
            title: "Follow the buoy", body: "Follow the buoy into port.",
          });
        }
      }
      const prepared = await runner.emitBeforeAgentStart("frostpetrel", undefined, []);
      const message = prepared?.messages?.[0];
      if (!message) return;
      if (typeof message !== "object" || !("content" in message) || typeof message.content !== "string") {
        throw new Error("Expected text context");
      }
      return message.content;
    } finally {
      await runner.emit({ type: "session_shutdown" });
      auth.close();
    }
  }

  const sub = { kind: "sub", id: "0-Lookout", name: "cisma-kitten", depth: 0, parentId: "Main" } as const;
  const main = await wake();
  expect(main).toContain("private logbook");
  expect(main).not.toContain("Survey the shore");
  expect(main).not.toContain("Follow the buoy");

  const worker = await wake(sub);
  if (SANDBOX_MODE === "postgres") {
    expect(worker).not.toContain("private logbook");
    expect(worker).toContain("Survey the shore");
    expect(worker).toContain("Follow the buoy");
  } else {
    expect(worker).toBeUndefined();
  }
  expect(await wake({ ...sub, name: "" })).toBeUndefined();
});

test("OMP runs the House hooks and dispatches catalog tools after a rejected call", async () => {
  const { runner, auth, session, commands, invoke } = await open(process.cwd());

  // The Host refuses to set a mode that the room already has. This command accepts it.
  const stopRecording = () => commands.get("orihon")?.handler("off", runner.createCommandContext());

  try {
    await runner.emit({ type: "session_start" });
    await stopRecording();
    const prepared = await runner.emitBeforeAgentStart("lighthouse", undefined, []);
    expect(prepared?.messages?.[0]).toMatchObject({
      customType: "athanor.context", content: expect.stringContaining("Presence: room study"),
    });

    await expect(invoke("recall", { query: "lighthouse", room: "garden" })).rejects.toThrow();
    const result = await invoke("recall", { query: "lighthouse" });
    expect(result.details).toMatchObject({ type: "recall", hits: expect.any(Array) });
    expect(JSON.stringify(result).includes(SANDBOX_TOKEN)).toBe(false);

    const mode = await invoke("orihon_mode", { mode: "log" });
    expect(mode.details).toEqual({ type: "orihon_mode_set", mode: "log" });

    const state = await invoke("room_state", {});
    expect(state.details).toMatchObject({ type: "library", action: "room_state_read", state: { room: "study" } });

    const boat = { body: "The OMP lamp is trimmed." };

    if (SANDBOX_MODE === "vault") {
      await expect(invoke("familiar_status", {})).rejects.toThrow("postgres_required");
      await expect(invoke("sleep", boat)).rejects.toThrow("postgres_required");
    } else {
      expect((await invoke("familiar_status", {})).details).toMatchObject({
        type: "library", action: "familiar_status", effective: expect.any(Object),
      });
      await invoke("sleep", boat);
      expect((await invoke("wake", {})).details).toMatchObject({ type: "continuity", action: "wake", boat });
    }
    await runner.emit({ type: "agent_end", messages: [] });
    expect(session.getEntries().at(-1)).toMatchObject({
      type: "custom", customType: "athanor.turn", data: { context: "Live", calls: SANDBOX_MODE === "vault" ? 6 : 7, orihon: "log" },
    });
  } finally {
    await stopRecording();
    await runner.emit({ type: "session_shutdown" });
    auth.close();
  }

  await expect(invoke("recall", { query: "lighthouse" })).rejects.toThrow("not active");
});
