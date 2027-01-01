import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { ExtensionContext, ToolCallEvent } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import { normalizeToolEventInput } from "@oh-my-pi/pi-coding-agent/extensibility/tool-event-input";
import { SessionManager } from "@oh-my-pi/pi-coding-agent/session/session-manager";
import { parseTool } from "../../core/src/catalog.ts";
import { HostFailure } from "../../core/src/client.ts";
import type { ServerResponse } from "../../core/src/wire.ts";
import { LessonGuard } from "../ttsr.ts";

type Evaluation = Extract<ServerResponse, { action: "lessons_evaluate" }>;
type Sent = { project?: string; surfaces: { surface: string; name?: string; path?: string; text?: string }[] };
type Answer = Evaluation | Error | "hang";

const token = "0123456789abcdef-house-token";

// This variable overrides every directory lookup below.
delete process.env.ATHANOR_PROJECT;

let root: string;
let room: string;
let reef: string;
let shoal: string;

beforeAll(() => {
  root = realpathSync(mkdtempSync(join(tmpdir(), "omp-ttsr-")));
  room = join(root, "room");
  reef = join(root, "reef");
  shoal = join(root, "shoal");
  mkdirSync(room);
  for (const repository of [reef, shoal]) mkdirSync(join(repository, ".git"), { recursive: true });
});
afterAll(() => rmSync(root, { recursive: true, force: true }));

function fires(...lessons: [id: number, urgency: "block" | "remind"][]): Evaluation {
  return {
    type: "commons", action: "lessons_evaluate", ast_unavailable: 0, active_project: null, stages: [],
    fired: lessons.map(([lesson_id, urgency]) => ({
      lesson_id, urgency, family: "coding", title: `Title ${lesson_id}`, body: `Body ${lesson_id}`,
      pattern_kind: "regex", matched_pattern: "x", fires: 1,
    })),
  };
}

/** One OMP session in the room. The Host gives the listed answers in order, then finds nothing. */
function open(answers: Answer[] = [], timeoutMs?: number) {
  const guard = new LessonGuard(timeoutMs);
  const sent: Sent[] = [];
  const notices: string[] = [];
  const ctx = {
    cwd: room,
    agent: { kind: "main", id: "Main", name: "main", depth: 0 },
    sessionManager: SessionManager.inMemory(room),
    ui: { notify: (message: string) => { notices.push(message); } },
  };
  const context = ctx as unknown as ExtensionContext;

  async function request(name: string, raw: unknown): Promise<ServerResponse> {
    // Record what the adapter's input schema would send.
    sent.push(parseTool(name, raw) as unknown as Sent);
    const answer = answers.shift() ?? fires();

    if (answer === "hang") return new Promise(() => {});
    if (answer instanceof Error) throw answer;

    return answer;
  }

  return {
    ctx, sent, notices,
    call: (toolName: string, input: Record<string, unknown>) => guard.tool({
      type: "tool_call", toolCallId: crypto.randomUUID(), toolName, input: normalizeToolEventInput(toolName, input),
    } as ToolCallEvent, context, request, token),
    prose: (text: string) => guard.prose(text, context, request),
  };
}

describe("an edit sends only its new text, under each file it changes", () => {
  const at = "@" + "@:";
  const formats: [name: string, input: Record<string, unknown>, files: Record<string, string>][] = [
    ["replace", { path: "a.ts", old_string: "OLD", new_string: "new" }, { "a.ts": "new" }],
    ["replace batch", {
      file_path: "a.ts", edits: [{ old_string: "OLD", new_string: "one" }, { oldText: "OLD", newText: "two" }],
    }, { "a.ts": "one\ntwo" }],
    ["unified diff", { path: "a.ts", diff: "--- a/OLD\n+++ b/OLD\n@@ OLD\n OLD\n-OLD\n+new" }, { "a.ts": "new" }],
    ["patch entries", {
      path: "a.ts", edits: [{ op: "update", diff: "@@ OLD\n-OLD\n+one" }, { op: "create", diff: "two\nthree" }],
    }, { "a.ts": "one\ntwo\nthree" }],
    ["apply_patch", {
      input: "*** Begin Patch\n*** Add File: a.ts\n+one\n+*** Update File: quoted\n*** Update File: b.ts\n*** Move to: c.ts\n"
        + "@@ OLD\n OLD\n-OLD\n+two\n*** Delete File: OLD\n*** End Patch",
    }, { "a.ts": "one\n*** Update File: quoted", "b.ts": "two" }],
    ["hashline", {
      input: "[a.ts#A1B2]\nPUT 1.=2:\n+one\n+[quoted#A1B2]\nCUT 4.=5\n[\"b c.ts\"#3C4D]\nPUT >2:\n++two",
    }, { "a.ts": "one\n[quoted#A1B2]", "b c.ts": "+two" }],
    ["hashline with mixed legacy headers", {
      input: "¶a.ts#A1B2\nPUT 1.=2:\n+one\n+¶quoted#A1B2\n[b.ts#A1B2]\nPUT 1.=1:\n+two\n  ¶¶\"c d.ts\"#3C4D\nPUT 1.=1:\n+three\n"
        + "¶[id].ts\nPUT 1.=1:\n+four",
    }, { "a.ts": "one\n¶quoted#A1B2", "b.ts": "two", "c d.ts": "three", "[id].ts": "four" }],
    ["find and replace blocks", {
      input: "*** Edit File: a.ts\n*** Find\nOLD\n*** Replace\none\n+two\n*** Find all\nOLD\n*** Cut\n*** Find\nOLD\n*** Paste After\n"
        + "*** Edit File: b.ts\n*** Replace Block: if (OLD) {\nif (three) {\n}\n*** Delete Block: function OLD(",
    }, { "a.ts": "one\n+two", "b.ts": "if (three) {\n}" }],
    ["find and rep markers", {
      input: `${at}open a.ts\n${at}find\nOLD\n${at}rep\none\n*** Find\n\\${at}find\n${at}find\nOLD\n${at}repn\ntwo\n`
        + `${at}open b.ts\n${at}find\nOLD\n${at}before\nthree\n${at}find\nOLD\n${at}rep`,
    }, { "a.ts": `one\n*** Find\n${at}find\ntwo`, "b.ts": "three" }],
    ["entries with their own paths", {
      _path: "a.ts", edits: [
        { old_string: "OLD", new_string: "one" }, { path: "b.ts", new_string: "two" }, { file: "b.ts", newText: "three" },
      ],
    }, { "a.ts": "one", "b.ts": "two\nthree" }],
    ["plain text as a diff", { path: "a.ts", diff: "one\ntwo" }, { "a.ts": "one\ntwo" }],
    ["plain text as a patch", { path: "a.ts", input: "one\ntwo" }, { "a.ts": "one\ntwo" }],
  ];

  test.each(formats)("%s", async (_, input, files) => {
    const omp = open();
    await omp.call("edit", input);

    expect(omp.sent.flatMap(({ surfaces }) => surfaces)).toEqual(Object.entries(files).map(([file, text]) => ({
      surface: "tool", name: "edit", path: join(room, file), text,
    })));
  });
});

test("each file in one edit is checked against its own project, and a shared lesson shows once", async () => {
  const omp = open([fires([1, "block"], [2, "block"]), fires([1, "block"], [3, "remind"])]);
  const result = await omp.call("edit", {
    input: `[${reef}/a.wgsl#A1B2]\nPUT 1.=1:\n+one\n[${shoal}/new/b.wgsl#A1B2]\nPUT 1.=1:\n+two`,
  });

  expect(omp.sent.map(({ project, surfaces }) => [project, surfaces.map(({ path }) => path)])).toEqual([
    ["reef", [`${reef}/a.wgsl`]],
    ["shoal", [`${shoal}/new/b.wgsl`]],
  ]);
  expect(result?.block).toBe(true);
  expect(Array.from(result?.reason.matchAll(/Title \d/g) ?? [], ([title]) => title)).toEqual(["Title 1", "Title 2", "Title 3"]);
  expect(omp.notices).toEqual([expect.stringContaining("Title 3 — Body 3")]);
});

test.each([
  ["a byte order mark", "\uFEFF[file1.wgsl#A1B2]", "[file2.wgsl#A1B2]"],
  ["a legacy header", "¶file1.wgsl#A1B2", "¶file2.wgsl#A1B2"],
  ["a byte order mark and a legacy header", "\uFEFF¶file1.wgsl#A1B2", "[file2.wgsl#A1B2]"],
])("%s does not hide the first file from lesson evaluation", async (_, first, second) => {
  const omp = open();
  await omp.call("edit", { input: `${first}\nPUT 1.=1:\n+one\n${second}\nPUT 1.=1:\n+two` });

  expect(omp.sent.flatMap(({ surfaces }) => surfaces.map(({ path, text }) => [path, text]))).toEqual([
    [join(room, "file1.wgsl"), "one"],
    [join(room, "file2.wgsl"), "two"],
  ]);
});

test("an AST rewrite checks replacements in each named repository, not the search pattern", async () => {
  const omp = open();
  await omp.call("ast_edit", {
    paths: [join(reef, "a.ts"), join(shoal, "b.ts")],
    ops: [{ pat: "old($X)", out: "safe($X)" }],
  });

  expect(omp.sent.map(({ project, surfaces }) => [project, surfaces[0].name, surfaces[0].text])).toEqual([
    ["reef", "ast_edit", "safe($X)"],
    ["shoal", "ast_edit", "safe($X)"],
  ]);
});

test("path-only contacts omit content, including the text being removed", async () => {
  const omp = open();
  await omp.call("edit", { path: "a.ts", diff: "-OLD" });
  await omp.call("read", { path: "ssh://tower:2222/code/reef/grid.sql:raw:2-3,5" });
  await omp.call("write", { path: "b.rs", content: "" });

  expect(omp.sent.flatMap(({ surfaces }) => surfaces)).toEqual([
    { surface: "tool", name: "edit", path: join(room, "a.ts") },
    { surface: "tool", name: "read", path: "ssh://tower:2222/code/reef/grid.sql" },
    { surface: "tool", name: "write", path: join(room, "b.rs") },
  ]);
});

test("the Host gets the starting project and later explicit paths, not a stale project after SSH", async () => {
  const omp = open();
  omp.ctx.cwd = shoal;
  await omp.call("bash", { command: "ls" });
  await omp.call("write", { path: join(reef, "a.ts"), content: "one" });
  await omp.call("bash", { command: "cargo test" });
  await omp.call("edit", { old_string: "OLD", new_string: "two" });
  await omp.call("write", { path: "ssh://tower/shoal/a.ts", content: "three" });
  await omp.prose("Reef is done.");
  await omp.call("bash", { command: `cd ${room} && ls` });
  await omp.prose("The room has no project.");
  omp.ctx.sessionManager = SessionManager.inMemory(room);
  await omp.prose("A new session.");

  expect(omp.sent.map(({ project, surfaces: [{ path }] }) => [project, path])).toEqual([
    ["shoal", `${shoal}/`],
    ["reef", `${reef}/a.ts`],
    [undefined, `${shoal}/`],
    [undefined, `${reef}/a.ts`],
    [undefined, "ssh://tower/shoal/a.ts"],
    [undefined, undefined],
    [undefined, `${room}/`],
    [undefined, undefined],
    ["shoal", undefined],
  ]);
});

test("text beyond the wire limits still arrives whole", async () => {
  const omp = open();
  const lines = Array.from({ length: 70_000 }, (_, i) => `// source line ${i}`).join("\n");
  const oneLine = `${"x".repeat(65_535)}😀 end`;
  await omp.call("write", { path: "lines.ts", content: lines });
  const linePieces = omp.sent.splice(0).flatMap(({ surfaces }) => surfaces);
  await omp.call("write", { path: "one-line.ts", content: oneLine });
  await omp.call("write", { path: `/${"deep/".repeat(120)}a.wgsl`, content: "tab\tbell\x07 half \ud83d" });
  const [first, second, odd] = omp.sent.flatMap(({ surfaces }) => surfaces);

  // The schema trims the newline at each piece boundary.
  expect(linePieces.map(({ text }) => text).join("\n")).toBe(lines);
  expect([first.text, second.text].join("")).toBe(oneLine);
  expect(odd.text).toBe("tab\tbell\ufffd half \ufffd");
  expect(odd.path).toEndWith("deep/a.wgsl");
});

const overlong: [name: string, toolName: string, input: Record<string, unknown>, path: string | undefined][] = [
  ["a long directory", "bash", { command: `cd /tmp/${"a".repeat(520)} && rm -rf /` }, `${"a".repeat(511)}/`],
  ["a cut emoji", "write", { path: `/ab/${"😀".repeat(256)}x`, content: "one" }, `${"😀".repeat(255)}x`],
  ["a blank path", "write", { path: "ssh://".padEnd(600, " "), content: "one" }, undefined],
];

test.each(overlong)("%s beyond the path limit does not skip a block lesson", async (_, toolName, input, path) => {
  const omp = open([fires([1, "block"])]);

  expect(await omp.call(toolName, input)).toMatchObject({ block: true });
  expect(omp.sent[0].surfaces[0].path).toBe(path);
  expect(omp.notices).toEqual([]);
});

test("the House token never leaves in tool text or a path, even where a wire limit would cut it", async () => {
  const omp = open();
  const tail = `${"d".repeat(500)}.ts`;
  await omp.call("write", { path: join(reef, token, "a.ts"), content: `key = "${token}"` });
  await omp.call("write", { path: join(reef, `${token}${tail}`), content: `${"x".repeat(65_530)}${token}` });
  const [short, ...long] = omp.sent.flatMap(({ surfaces }) => surfaces);

  expect(omp.sent.map(({ project }) => project)).toEqual(["reef", "reef"]);
  expect(short).toMatchObject({ path: `${reef}/[redacted]/a.ts`, text: 'key = "[redacted]"' });
  expect(long.map(({ text }) => text).join("")).toBe(`${"x".repeat(65_530)}[redacted]`);
  expect(long[0].path).toBe(`redacted]${tail}`);
});

describe("a failed check never blocks", () => {
  const refused = (code: string) => new HostFailure({
    class: "configuration", code, message: "refused", retryable: false, hop: { layer: "host", file: "room.rs", line: 1 },
  });
  const write = { path: "a.ts", content: "one" };

  test("a lost or hung Host is reported once for each outage", async () => {
    const lost = new Error("Host connection lost");
    const omp = open([lost, "hang", fires(), lost], 20);

    for (let call = 0; call < 2; call++) expect(await omp.call("write", write)).toBeUndefined();
    expect(omp.notices).toHaveLength(1);

    for (let call = 0; call < 2; call++) expect(await omp.call("write", write)).toBeUndefined();
    expect(omp.notices).toHaveLength(2);
  });

  test("a Vault House stays quiet, while other refusals are reported", async () => {
    const omp = open([refused("postgres_required"), refused("spirit_not_bound")]);

    expect(await omp.call("write", write)).toBeUndefined();
    expect(omp.notices).toEqual([]);
    expect(await omp.call("write", write)).toBeUndefined();
    expect(omp.notices).toHaveLength(1);
  });

  test("a block already received survives a failure on the next file", async () => {
    const omp = open([fires([1, "block"]), new Error("Host connection lost")]);

    const result = await omp.call("edit", {
      input: `[${reef}/a.ts#A1B2]\nPUT 1.=1:\n+one\n[${shoal}/b.ts#A1B2]\nPUT 1.=1:\n+two`,
    });

    expect(omp.sent.map(({ project, surfaces }) => [project, surfaces])).toEqual([
      ["reef", [{ surface: "tool", name: "edit", path: join(reef, "a.ts"), text: "one" }]],
      ["shoal", [{ surface: "tool", name: "edit", path: join(shoal, "b.ts"), text: "two" }]],
    ]);
    expect(omp.notices).toEqual([expect.stringContaining("lessons unavailable")]);
    expect(result).toMatchObject({ block: true, reason: expect.stringContaining("Body 1") });
  });
});

test("a reminder falling back to its title rings once without match details", async () => {
  const answer = fires([1, "remind"]);
  answer.fired[0].body = answer.fired[0].title;
  const omp = open([answer]);
  await omp.prose("All done.");

  expect(omp.notices).toHaveLength(1);
  expect(omp.notices[0].match(/Title 1/g)).toEqual(["Title 1"]);
  expect(omp.notices[0]).not.toContain("Matched:");
});

test("Blender MCP calls latch the blender project, forward code or JSON args, and redact the House token", async () => {
  const omp = open([fires(), fires([1056, "remind"]), fires([1057, "remind"]), fires()]);

  await omp.call("mcp__blender_scene", {});
  await omp.call("mcp__blender_exec", { code: `view_transform = "AgX" # ${token}` });
  await omp.call("mcp__blender_nodes", { material: "Hair", node: "ShaderNodeBsdfHairPrincipled" });
  await omp.call("mcp__blender_file", { action: "open", filepath: "/srv/blender/sheep.blend" });

  expect(omp.sent.map(({ project, surfaces }) => [project, surfaces])).toEqual([
    ["blender", [{ surface: "tool", name: "mcp__blender_scene", path: `${room}/` }]],
    ["blender", [{ surface: "tool", name: "mcp__blender_exec", path: `${room}/`, text: 'view_transform = "AgX" # [redacted]' }]],
    ["blender", [{
      surface: "tool",
      name: "mcp__blender_nodes",
      path: `${room}/`,
      text: '{"material":"Hair","node":"ShaderNodeBsdfHairPrincipled"}',
    }]],
    ["blender", [{
      surface: "tool",
      name: "mcp__blender_file",
      path: "/srv/blender/sheep.blend",
      text: '{"action":"open","filepath":"/srv/blender/sheep.blend"}',
    }]],
  ]);
  expect(omp.notices).toEqual([
    expect.stringContaining("Title 1056 — Body 1056"),
    expect.stringContaining("Title 1057 — Body 1057"),
  ]);
});
