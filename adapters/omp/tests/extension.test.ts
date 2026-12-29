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

  let issued = 0;

  async function invoke(toolName: string, input: Record<string, unknown>) {
    const tool = tools.get(toolName);

    if (!tool) throw new Error(`Missing OMP tool: ${toolName}`);

    const toolCallId = crypto.randomUUID();
    issued++;
    const decision = await runner.emitToolCall({ type: "tool_call", toolCallId, toolName, input });

    if (decision?.block) throw new Error(decision.reason ?? "Tool blocked");

    return tool.definition.execute(toolCallId, decision?.input ?? input, undefined, undefined, runner.createContext());
  }

  return { runner, session, auth, commands, invoke, issued: () => issued };
}

test("arbitrary subagents receive shared, project and task lessons instead of personal Recall", async () => {
  const cwd = resolve(SANDBOX_DIR, "context-worktree");
  await Bun.write(resolve(cwd, ".athanor-project"), "door-harbour\n");
  await Bun.write(resolve(cwd, ".omp/agents/worker-alpha.md"),
    "---\nname: worker-alpha\ndescription: Pilot\nspecialty: 3d\nstage: ship\n---\nPrivate instructions.");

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
            kind: "lesson", family: "coding", slug: "door-shared", tags: ["familiar-role:shared"],
            title: "Share the watch", body: "Share the watch at sea.",
          });
          await invoke("remember", {
            kind: "lesson", family: "coding", slug: "door-sextant",
            title: "Survey the shore", body: "Survey the shore with a sextant before landing.",
          });
          await invoke("remember", {
            kind: "lesson", family: "project", project: "door-harbour", slug: "door-harbour-marker",
            title: "Follow the buoy", body: "Follow the buoy into port.",
          });
          await invoke("remember", {
            kind: "lesson", family: "coding", slug: "door-volume", tags: ["specialty-3d"],
            title: "Preserve volume", body: "Inspect the hull geometry.",
          });
          await invoke("remember", {
            kind: "lesson", family: "coding", slug: "door-launch", tags: ["stage-ship"],
            title: "Raise the pennant", body: "Check the manifest.",
          });
        }
      }
      const query = agent ? "Complete assignment thoroughly:\n\nRepair the frostpetrel sextant" : "frostpetrel";
      const prepared = await runner.emitBeforeAgentStart(query, undefined, []);

      if (agent && SANDBOX_MODE === "postgres") {
        await expect(invoke("set_active_project", { project: "door-harbour" })).rejects.toThrow("primary agent");
        const explicit = await invoke("prepare_context", { query: "frostpetrel", max_bytes: 8192 });
        const { text } = explicit.details as { text: string };
        expect(text).toContain("Share the watch");
        expect(text).toContain("Follow the buoy");
        expect(text).not.toContain("private logbook");
        if (agent.name) {
          expect(text).toContain("Preserve volume");
          expect(text).toContain("Raise the pennant");
        }
      }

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

  const sub = { kind: "sub", id: "0-Lookout", name: "worker-alpha", depth: 0, parentId: "Main" } as const;
  const main = await wake();
  expect(main).toContain("private logbook");
  expect(main).not.toContain("Survey the shore");
  expect(main).not.toContain("Follow the buoy");

  const worker = await wake(sub);
  if (SANDBOX_MODE === "postgres") {
    expect(worker).not.toContain("private logbook");
    expect(worker).toContain("Share the watch");
    expect(worker).toContain("Survey the shore");
    expect(worker).toContain("Follow the buoy");
    expect(worker).toContain("Preserve volume");
    expect(worker).toContain("Raise the pennant");
  } else {
    expect(worker).toBeUndefined();
  }
  const unnamed = await wake({ ...sub, name: "" });
  if (SANDBOX_MODE === "postgres") {
    expect(unnamed).toContain("Follow the buoy");
    expect(unnamed).not.toContain("private logbook");
    expect(unnamed).not.toContain("Preserve volume");
    expect(unnamed).not.toContain("Raise the pennant");
  } else {
    expect(unnamed).toBeUndefined();
  }
});

test.skipIf(SANDBOX_MODE !== "postgres")("a persisted task reads its primary's pin without inheriting write access", async () => {
  const project = "door-headland";
  const primary = await open(SANDBOX_DIR);
  const task = await open(SANDBOX_DIR, { kind: "sub", id: "3-Tide", name: "worker-alpha", depth: 0, parentId: "Main" });
  try {
    await primary.runner.emit({ type: "session_start" });
    await primary.invoke("remember", {
      kind: "lesson", family: "project", project, slug: "route", title: "Take the long route", body: "Avoid the shoals.",
    });
    await primary.invoke("set_active_project", { project, session_id: "foreign" });
    const parentSession = resolve(SANDBOX_DIR, `2026-12-22T01-00-00-000Z_${primary.session.getSessionId()}.jsonl`);
    await task.session.newSession({ parentSession, forkTrigger: "task" });
    await task.runner.emit({ type: "session_start" });

    const packet = await task.invoke("prepare_context", { query: "Check the chart", max_bytes: 8192, session_id: "foreign" });
    expect(packet.details).toMatchObject({ text: expect.stringContaining("Take the long route") });
    const contact = await task.invoke("lessons_evaluate", {
      session_id: "foreign", project_session_id: "foreign",
      surfaces: [{ surface: "tool", name: "bash", text: "cargo test" }],
    });
    expect(contact.details).toMatchObject({ active_project: project });
    await expect(task.invoke("set_active_project", { project: null })).rejects.toThrow("primary agent");
    expect((await primary.invoke("active_project", {})).details).toMatchObject({ active_project: project });
  } finally {
    await task.runner.emit({ type: "session_shutdown" });
    await primary.runner.emit({ type: "session_shutdown" });
    task.auth.close();
    primary.auth.close();
  }
});

for (const agent of [undefined, { kind: "sub", id: "8-Sun", name: "worker-alpha", depth: 1, parentId: "Main" }] as const) {
  test.skipIf(SANDBOX_MODE !== "postgres")(`${agent?.name ?? "Main"} sees lessons in the tool result and next model context`, async () => {
    const { runner, auth, session, invoke } = await open(SANDBOX_DIR, agent);
    const lane = agent ? "child" : "main";
    const tool = `door-sunrise-${lane}`;
    const prose = `door-nightfall-${lane}`;
    const input = { path: "sky.txt", content: tool };
    const call = (toolCallId: string) => runner.emitToolCall({ type: "tool_call", toolName: "write", toolCallId, input });
    const result = (toolCallId: string, actor?: ExtensionAgentIdentity) => runner.emitToolResult({
      type: "tool_result", toolName: "write", toolCallId, input, details: undefined, isError: false,
      content: [{ type: "text", text: "Wrote the forecast" }],
    }, actor);

    try {
      await runner.emit({ type: "session_start" });
      for (const [slug, title, scope] of [[tool, "Watch the sunrise", "tool"], [prose, "Check the tide", "text"]]) {
        const { details } = await invoke("remember", { kind: "lesson", family: "coding", slug, title, body: title });
        await invoke("update_lesson", {
          target: { family: "coding", id: Number((details as { id: number }).id), expected_title: title },
          patch: { trigger: { condition: [slug], trigger_scope: [scope], urgency: "remind", repeat_cooldown_turns: 3 } },
        });
      }

      expect(await call("first")).toBeUndefined();
      const other = { kind: "sub", id: "advisor", name: "advisor", depth: 0, parentId: "Main" } as const;
      expect(await result("first", other)).toBeUndefined();
      expect(await result("unrelated")).toBeUndefined();
      expect((await result("first"))?.content).toEqual([
        { type: "text", text: "Wrote the forecast" },
        { type: "text", text: expect.stringContaining("Watch the sunrise") },
      ]);
      expect(await call("repeat")).toBeUndefined();
      expect(await result("repeat")).toBeUndefined();
      expect(await runner.emitContext([])).toEqual([]);

      await runner.emit({ type: "agent_end", messages: [{
        role: "assistant", content: [{ type: "text", text: prose }], stopReason: "stop", timestamp: Date.now(),
        api: "anthropic-messages", provider: "anthropic", model: "lighthouse",
        usage: {
          input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0,
          cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 },
        },
      }] });
      const resume = () => runner.emit({ type: "session_switch", reason: "resume", previousSessionFile: session.getSessionFile() });
      await resume();
      expect(await runner.emitContext([])).toMatchObject([{
        role: "user", attribution: "agent", synthetic: true, content: [{ type: "text", text: expect.stringContaining("Check the tide") }],
      }]);
      await resume();
      expect(await runner.emitContext([])).toEqual([]);
    } finally {
      await runner.emit({ type: "session_shutdown" });
      auth.close();
    }
  });
}

test("post-edit failures reach the room and arbitrary children, with independent retry budgets", async () => {
  const cwd = resolve(SANDBOX_DIR, "post-edit");
  const path = resolve(cwd, "pier.rs");
  const child = { kind: "sub", id: "7-Pier", name: "worker-alpha", depth: 1, parentId: "Main" } as const;
  const source = (n: number) => `// ${"x".repeat(66_000)}\nfn launch() {\n${"    if open { sail(); }\n".repeat(n)}}\n`;
  await Bun.write(resolve(cwd, ".athanor-project"), "door-pier\n");
  await Bun.write(path, source(16));
  const { runner, auth } = await open(cwd);

  function result(agent?: ExtensionAgentIdentity) {
    return runner.emitToolResult({
      type: "tool_result", toolName: "edit", toolCallId: crypto.randomUUID(),
      input: { input: "@@:open pier.rs\n@@:find\n    sail();\n@@:rep\n    if open { sail(); }" },
      content: [{ type: "text", text: "Applied one hunk" }], details: undefined, isError: false,
    }, agent);
  }

  try {
    await runner.emit({ type: "session_start" });

    for (const agent of [undefined, child]) {
      for (let attempt = 0; attempt < 2; attempt++) {
        const failure = await result(agent);
        expect(failure?.isError).toBe(true);
        expect(failure?.content?.[0]).toEqual({ type: "text", text: "Applied one hunk" });
        const body = failure?.content?.at(-1);

        if (body?.type !== "text") throw new Error("Missing model-visible retry");
        expect(body.text).toContain(path);
        expect(body.text).toMatch(/launch[^\n]*2-19[^\n]*\b16 decision points\b.*limit 15\b/);
        expect(body.text).toMatch(/retry[^\n]*before moving on/i);
        expect(body.text).toMatch(/full lessons[^\n]*door-pier[^\n]*family: project/i);
        expect(body.text).toMatch(/judge[^\n]*stage\/step/i);
      }

      const released = await result(agent);
      expect(released?.isError).toBe(false);
      expect(released?.content?.at(-1)).toMatchObject({ text: expect.stringMatching(/retry limit.*review manually/i) });
      expect(await result(agent)).toBeUndefined();
    }

    // Isolate decision-point advisories from the independent packed-statement rule.
    const spaced = (n: number) => source(n).replaceAll("}\n", "}\n\n");
    await Bun.write(path, spaced(11));
    expect(await result()).toMatchObject({
      isError: false, content: [expect.anything(), { type: "text", text: expect.stringContaining("11 decision points") }],
    });
    await Bun.write(path, spaced(10));
    expect(await result()).toBeUndefined();
    await Bun.write(path, source(16));
    expect((await result())?.isError).toBe(true);
    expect(await result(child)).toBeUndefined();
  } finally {
    await runner.emit({ type: "session_shutdown" });
    auth.close();
  }
});

test("retries compare with the original file until the new violation is fixed", async () => {
  const { runner, auth } = await open(SANDBOX_DIR);
  const path = resolve(SANDBOX_DIR, "inherited.ts");
  const source = (branches: number) => [
    "function legacyFoo() {", "  work();\n".repeat(178) + "}",
    "function newBar() {", "  if (ready) work();\n".repeat(branches) + "}",
  ].join("\n");
  const edit = (oldText: string, newText: string) => runner.emitToolResult({
    type: "tool_result", toolName: "edit", toolCallId: crypto.randomUUID(), input: { path },
    content: [], details: { path, oldText, newText }, isError: false,
  });

  try {
    await runner.emit({ type: "session_start" });
    for (const [before, after] of [[1, 17], [17, 16]]) {
      const failure = await edit(source(before), source(after));
      expect(failure?.isError).toBe(true);
      const report = failure?.content?.at(-1);

      if (report?.type !== "text") throw new Error("Missing structural retry");
      expect(report.text).toContain("newBar");
      expect(report.text).not.toContain("legacyFoo");
    }

    expect(await edit(source(16), source(1))).toBeUndefined();
    // Once the old debt is removed, reintroducing it must start a fresh retry sequence.
    const clean = "function legacyFoo() {}\nfunction newBar() {}";
    expect(await edit(source(1), clean)).toBeUndefined();
    expect(await edit(clean, source(1))).toMatchObject({
      isError: true, content: [{ type: "text", text: expect.stringContaining("legacyFoo") }],
    });
  } finally {
    await runner.emit({ type: "session_shutdown" });
    auth.close();
  }
});

test("write, mixed edit and resolved AST changes check the applied files, not previews", async () => {
  const cwd = resolve(SANDBOX_DIR, "structural-worker");
  const path = resolve(cwd, "port.ts");
  const wall = `function unload() {\n  const cargo = read();\n  if (!cargo) return;\n${"  store(cargo);\n".repeat(32)}}`;
  const flags = `function move(ok: boolean) {
    if (ok) { ship.arriving = true; ship.docked = false; ship.status = "inbound"; }
    else { ship.arriving = false; ship.docked = true; ship.status = "ready"; }
  }`;
  await Bun.write(path, wall);
  const { runner, auth } = await open(cwd, { kind: "sub", id: "0-Port", name: "explore", depth: 0, parentId: "Main" });
  const emit = (toolName: string, details: unknown, isError = false) => runner.emitToolResult({
    type: "tool_result", toolName, toolCallId: crypto.randomUUID(), input: { path }, content: [], details, isError,
  });
  const applied = { files: ["port.ts"], applied: true };
  const resolution = { action: "apply", sourceToolName: "ast_edit", sourceResultDetails: applied };

  try {
    await runner.emit({ type: "session_start" });
    expect(await emit("write", {}, true)).toBeUndefined();
    expect(await emit("ast_edit", { ...applied, applied: false })).toBeUndefined();
    expect(await emit("resolve", { ...resolution, action: "discard" })).toBeUndefined();
    expect(await emit("write", { resolvedPath: path })).toMatchObject({
      isError: true, content: [{ type: "text", text: expect.stringContaining("#200") }],
    });
    await Bun.write(path, flags);
    expect(await emit("bash", { toolCommands: [{ tool: "resolve", mode: "execute", exitCode: 0, inner: resolution }] }))
      .toMatchObject({ isError: true, content: [{ type: "text", text: expect.stringContaining("#687") }] });

    await Bun.write(path, "function move() { return; }");
    expect(await emit("resolve", resolution)).toBeUndefined();
    await Bun.write(path, wall);
    expect(await emit("resolve", resolution)).toMatchObject({
      isError: true, content: [{ type: "text", text: expect.stringContaining("#200") }],
    });
    const changed = { path: resolve(cwd, "second.ts"), newText: wall, oldText: "function unload() {}" };
    const mixed = await emit("edit", { perFileResults: [{ path: "other.ts", isError: true }, changed] }, true);
    expect(mixed?.content).toMatchObject([{ type: "text", text: expect.stringContaining("#200") }]);
    await Bun.write(path, flags);
    expect((await emit("ast_edit", applied))?.isError).toBe(true);
  } finally {
    await runner.emit({ type: "session_shutdown" });
    auth.close();
  }
});

test("OMP runs the House hooks and dispatches catalog tools after a rejected call", async () => {
  const { runner, auth, session, commands, invoke, issued } = await open(process.cwd());

  // The Host refuses to set a mode that the room already has. This command accepts it.
  const stopRecording = () => commands.get("orihon")?.handler("off", runner.createCommandContext());

  try {
    await runner.emit({ type: "session_start" });
    await stopRecording();
    const prepared = await runner.emitBeforeAgentStart("lighthouse", undefined, []);
    expect(prepared?.messages?.[0]).toMatchObject({
      customType: "athanor.context", content: expect.stringContaining("Presence: room study"),
    });

    const body = "The amber petrel nested near the beacon.";
    await invoke("remember", { kind: "memory", scope: { scope: "private" }, title: "Amberpetrel", body });
    await expect(invoke("recall", { query: "amberpetrel", room: "garden" })).rejects.toThrow();
    const result = await invoke("recall", { query: "amberpetrel" });
    const block = result.content[0];

    if (block?.type !== "text") throw new Error("Missing model-visible recall");
    const shown = JSON.parse(block.text);
    expect(shown).toEqual(result.details);
    expect(shown.hits).toContainEqual(expect.objectContaining({ excerpt: expect.stringContaining(body) }));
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
      type: "custom", customType: "athanor.turn", data: { context: "Live", calls: issued(), orihon: "log" },
    });
  } finally {
    await stopRecording();
    await runner.emit({ type: "session_shutdown" });
    auth.close();
  }

  await expect(invoke("recall", { query: "lighthouse" })).rejects.toThrow("not active");
});

test("the provider sees each recalled item once until OMP compacts, even with a retained tail", async () => {
  const { runner, auth, session, invoke } = await open(SANDBOX_DIR!);
  const query = "windlassbeacon";
  const first = "windlassbeacon bronze vane marks the northern pier.";
  const second = "windlassbeacon canvas flags mark the winter berth.";
  const remember = (body: string) => invoke("remember", {
    scope: { scope: "private" }, kind: "memory", title: `${query} ${body.split(" ")[1]}`, body,
  });
  let clock = Date.now();
  async function turn(prompt = query) {
    const prepared = await runner.emitBeforeAgentStart(prompt, undefined, []);
    const id = session.appendMessage({ role: "user", content: prompt, timestamp: ++clock });
    let original: string | undefined;
    for (const row of prepared?.messages ?? []) {
      if (typeof row === "string" || row.customType !== "athanor.context") continue;
      if (typeof row.content !== "string") throw new Error("Missing prepared text");
      original = row.content;
      session.appendCustomMessageEntry(row.customType, row.content, row.display, row.details, "user", ++clock);
    }
    const history = session.buildSessionContext().messages;
    const visible = await runner.emitContext(history);
    const latest = visible.findLast(row => row.role === "custom" && row.customType === "athanor.context");
    if (latest?.role !== "custom") throw new Error("Missing provider context");
    if (!original) throw new Error("Missing new prepared context");
    return { id, content: latest.content, original };
  }

  try {
    await runner.emit({ type: "session_start" });
    await remember(first);
    const initial = await turn();
    expect(initial.content).toContain(first);
    await remember(second);
    const shifted = await turn();
    expect(shifted.content).toContain(second);
    expect(shifted.original).toContain(first);
    expect(shifted.content).not.toContain(first);
    session.appendCompaction("Earlier work", undefined, initial.id, 500);
    const restored = await turn();
    expect(restored.content).toContain(first);
    expect(restored.content).toContain(second);
    const unrelated = await turn("quartzite");
    expect(unrelated.original).toContain('): "quartzite"');
  } finally {
    await runner.emit({ type: "session_shutdown" });
    auth.close();
  }
});
