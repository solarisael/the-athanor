import { expect, test } from "bun:test";
import { z } from "zod/v4";
import { catalog, clientCommand, parseTool, type ClientCommand } from "../src/catalog.ts";
import { shared, tool } from "../src/tool.ts";
import { organArgs, organCommands, type OrganTool } from "./organ-commands.ts";

const uuid = "abcde123-0000-0000-0000-000000000001";
const digest = "ac".repeat(32);
const memory = {
    kind: "memory", title: "Shore", body: "New light", event_date: "2024-02-29",
    scope: { scope: "up", min_elevation: 0 }, supersedes: 401,
} as const;
const cast = {
    cast_id: uuid, spell_id: "review", phase: "delivered", honesty: "primary", bounces: 1, target_digest: digest,
} as const;
const evidence = {
    manifest_targets: 2, covered: 2, not_covered: 0, findings: 1, bad_quotes: 0,
    verifier: { status: "passed", findings_sampled: 1, clean_sampled: 1 },
} as const;

const commands: Record<string, ClientCommand> = {
    recall: { type: "recall_query", query: "beacon", limit: 3, include_neighbors: true },
    remember: { type: "remember_write", ...memory },
    amend_memory: { type: "amend_memory", target_id: 401, changed: "Lamp repaired" },
    canon_write: { type: "canon_write", owner: "house", entity_type: "building", name: "Tower", summary: "Light", scope: { scope: "company" } },
    hallway_post: { type: "hallway_post", hallway: "port", thread: "light", body: "Signal", reply_to: 2 },
    hallway_knock_create: { type: "hallway_knock_create", target_room: "study", prompt: "Check", ttl_secs: 3, message_sequence: 4 },
    hallway_knock_step: { type: "hallway_knock_step", knock_id: uuid, event: "settle_started" },
    docket_post_quest: { type: "docket", action: "post_quest", goal_id: 2, slug: "lights", title: "Restore power" },
    docket_claim: { type: "docket", action: "claim", quest_id: 3 },
    docket_submit: { type: "docket", action: "submit", quest_id: 3, attempt_id: 4, summary: "Lamp on" },
    docket_settle_item: { type: "docket_settle_item", quest_id: 3, attempt_id: 4, item_id: 5, verdict: "met" },
    docket_abandon: { type: "docket", action: "abandon", quest_id: 3, reason: "Storm" },
    restart_request: { type: "restart", action: "request", reason: "Maintenance", capability_digest: digest },
    restart_transition: { type: "restart", action: "transition", event: "keeper_claim", intent_id: uuid, proof_digest: digest },
    giga_review: { type: "giga_review", candidate_id: 7, event: "park_curio", note: "Wait" },
    chat_say: { type: "chat_say", turn_id: uuid, text: "Hello" },
    orihon_mode: { type: "orihon_mode_set", mode: "fold" },
    spell_cast_evidence: { type: "spell_cast_evidence", cast, evidence },
    worker_step: { type: "worker_step", instance_id: uuid, event: "bind_session" },
    spirit_step: { type: "spirit_step", target_room: "study", event: "reopen" },
    prepare_context: { type: "prepare_context", query: "torch", max_bytes: 2048 },
    ...organCommands,
};

test("every catalog tool has a checked Host command", () => {
    expect(Object.keys(commands).sort()).toEqual(catalog.map(tool => tool.name).sort());
});

for (const [name, expected] of Object.entries(commands)) {
    test(`${name} issues the Host command and refuses tag injection`, () => {
        const { type, ...args } = expected;

        if ("action" in args) Reflect.deleteProperty(args, "action");

        expect(parseTool(name, args)).toEqual(expected);
        expect(clientCommand.parse(expected)).toEqual(expected);
        expect(() => parseTool(name, { ...args, type })).toThrow(z.ZodError);
        if ("action" in expected) expect(() => parseTool(name, { ...args, action: expected.action })).toThrow(z.ZodError);
        expect(clientCommand.safeParse({ ...expected, operator: "someone" }).success).toBeFalse();
    });
}

test("only the issuing schema can supply validated arguments", async () => {
    const entry = catalog.find(tool => tool.name === "remember");

    if (!entry) throw new Error("Missing remember");

    const args = await entry.schema.parseAsync(memory);
    const command = entry.command(args);

    expect(clientCommand.parse(command)).toBe(command);
    expect(Reflect.set(args.scope as object, "scope", "company")).toBeFalse();
    expect(() => entry.command({ ...args })).toThrow();
    expect(clientCommand.safeParse({ ...command, scope: { scope: "up" } }).success).toBeFalse();
    expect(() => parseTool("subscribe", { topic: "chat" })).toThrow();
});

test("memory dates, identifiers and nested scope cannot smuggle invalid authority", () => {
    for (const change of [
        { event_date: "2023-02-29" }, { event_date: "0000-01-01" }, { supersedes: 2 ** 53 }, { supersedes: 0 },
        { scope: { scope: "private", min_elevation: 1 } }, { scope: { scope: "up", min_elevation: 32_768 } },
        { scope: { scope: "company", room: "study" } }, { family: "coding" },
        { room: "garden" }, { rule: "Check the tide." }, { rule: null },
    ]) expect(() => parseTool("remember", { ...memory, ...change })).toThrow();
});

test("lesson families accept only their own fields and shorter text limits", () => {
    const base = { kind: "lesson", slug: "optics", title: "Lens", body: "Polish" } as const;

    for (const fields of [
        { family: "coding", tags: ["glass"] as string[] },
        { family: "project", project: "harbor", tags: ["specialty-3d"] as string[] },
        { family: "audio", stage: "mix", tags: ["stage-build"] as string[] },
        { family: "design", tags: ["unsloppify"] as string[] },
        { family: "writing", tags: ["type-taste"] as string[] },
    ] as const) {
        const lesson = { ...base, ...fields };
        expect(parseTool("remember", lesson)).toEqual({ type: "remember_write", ...lesson });
        const commons = { ...lesson, room: "house" as const };
        expect(parseTool("remember", commons)).toEqual({ type: "remember_write", ...commons });
        const replacement = { ...lesson, rule: "Keep the lens clean.", supersedes: 401 };
        expect(parseTool("remember", replacement)).toEqual({ type: "remember_write", ...replacement });
        expect(() => parseTool("remember", { ...lesson, event_date: null })).toThrow(/event_date/);
        expect(() => parseTool("remember", { ...lesson, room: "garden" })).toThrow();
    }

    for (const fields of [
        { family: "project" }, { family: "audio" }, { family: "coding", tags: ["bad--slug"] },
        { family: "writing", stage: "build" }, { family: "coding", project: "harbor" },
        { family: "design", title: "x".repeat(201) }, { family: "coding", body: "x".repeat(16_385) },
        { family: "coding", supersedes: 0 }, { family: "writing", authority_state: "active" },
    ]) expect(() => parseTool("remember", { ...base, ...fields })).toThrow();
});

test("lesson rules are one nonempty line of at most 240 Unicode characters on write and patch", () => {
    const lesson = { kind: "lesson", family: "design", slug: "optics", title: "Lens", body: "Polish" };
    const write = (rule: string) => parseTool("remember", { ...lesson, rule });
    const patch = (rule: string) => parseTool("update_lesson", { ...organArgs("update_lesson"), patch: { rule } });
    const full = "𝔽".repeat(240);

    expect(write(full)).toMatchObject({ rule: full });
    expect(patch(full)).toMatchObject({ patch: { rule: full } });
    for (const bad of ["", " \t", "\u200b", `${full}x`, "a\rb", "a\nb", "a\u2028b", "a\u2029b"]) {
        expect(() => write(bad)).toThrow();
        expect(() => patch(bad)).toThrow();
    }
});

test("familiar roles are lesson tags, not general-purpose slugs", () => {
    const tags = ["shared", "scout", "executor", "tester", "verifier", "builder"].map(role => `familiar-role:${role}`);
    const target = { ...organCommands.giga_promote_coding_lesson.target, tags };

    expect(parseTool("giga_promote_coding_lesson", { candidate_id: 1, target })).toMatchObject({ target });
    expect(parseTool("update_lesson", { ...organArgs("update_lesson"), patch: { tags } })).toMatchObject({ patch: { tags } });
    for (const tag of tags) {
        expect(parseTool("lessons", { family: "coding", tag })).toMatchObject({ tag });
    }

    const coding = { kind: "lesson", family: "coding", slug: "lamp", title: "Lamp", body: "Trim the wick.", tags };
    expect(parseTool("remember", coding)).toMatchObject({ tags });
    expect(() => parseTool("remember", { ...coding, slug: tags[0] })).toThrow();
    for (const tag of ["familiar-role:unknown", "other:scout", "familiar-role:Scout"]) {
        expect(() => parseTool("remember", { ...coding, tags: [tag] })).toThrow();
        expect(() => parseTool("lessons", { family: "coding", tag })).toThrow();
    }
});

test("prepared context accepts a familiar and project without widening slugs or room authority", () => {
    const args = { query: "torch", max_bytes: 8192, familiar: "Scout One", project: "door-reef", session_id: "s", specialty: "3d", stage: "prove" } as const;
    const command = { type: "prepare_context", ...args } as const;

    expect(parseTool("prepare_context", args)).toEqual(command);
    expect(clientCommand.parse(command)).toEqual(command);
    for (const change of [
        { familiar: "" }, { familiar: "x".repeat(129) }, { project: "familiar-role:shared" }, { room: "garden" },
        { session_id: "x".repeat(129) }, { project: "3d" }, { specialty: "a b" }, { stage: "mix" },
    ]) {
        expect(() => parseTool("prepare_context", { ...args, ...change })).toThrow();
    }
});

test("notebook reads accept the full positive u16 range and writes count characters", () => {
    const book_id = "Harbour notes";
    expect(parseTool("worker_notebook_read", { book_id })).toEqual({
        type: "library", action: "worker_notebook_read", book_id, limit: 50,
    });
    expect(parseTool("worker_notebook_read", { book_id, limit: 65_535 })).toMatchObject({ limit: 65_535 });
    const body = "é".repeat(65_536);
    expect(parseTool("worker_notebook_append", { book_id, body })).toEqual({
        type: "library", action: "worker_notebook_append", book_id, body,
    });
});

test("text limits count trimmed Unicode scalar values, not UTF-16 units", () => {
    const query = "𝔽".repeat(512);
    expect(parseTool("recall", { query: `\u0085${query}\t` })).toEqual({ type: "recall_query", query });

    for (const invalid of [`${query}x`, "\u200b\ufeff", "a\0b", "a\u0085b", "\ud800"]) {
        expect(() => parseTool("recall", { query: invalid })).toThrow();
    }
});

test("terminal casts require compatible honesty and strictly tagged verifier observations", () => {
    for (const change of [
        { phase: "running" }, { honesty: "disclosed_fallback" }, { phase: "degraded", honesty: "silent_fallback" },
        { cast_id: uuid.toUpperCase() }, { bounces: -1 }, { target_digest: digest.toUpperCase() }, { proof: true },
    ]) expect(() => parseTool("spell_cast_evidence", { cast: { ...cast, ...change }, evidence })).toThrow();

    for (const change of [
        { covered: 2 ** 32 }, { findings: -1 }, { verdict: "met" }, { verifier: { status: "passed" } },
        { verifier: { status: "failed", clean_sampled: 0 } }, { verifier: { ...evidence.verifier, override: true } },
    ]) expect(() => parseTool("spell_cast_evidence", { cast, evidence: { ...evidence, ...change } })).toThrow();
});

test("organ tools refuse half-formed writes, mixed modes and authority the House never grants", () => {
    const refused: [OrganTool, Record<string, unknown>][] = [
        ["sleep", { body: "é".repeat(40_000) }],
        ["anamnesis", { query: undefined }],
        ["anamnesis_write", { ramp: undefined }],
        ["anamnesis_write", { operation: "append_rep" }],
        ["thread_memories", { memory_ids: [] }],
        ["canon_read", { selector: { by: "id", name: "Tower" } }],
        ["spellbook_write", { scope: "house" }],
        ["spellbook_write", { page: { version: 1, guide: null } }],
        ["worker_notebook_append", { book_id: " " }],
        ["worker_notebook_append", { familiar: "x".repeat(129) }],
        ["worker_notebook_append", { body: "x".repeat(65_537) }],
        ["worker_notebook_append", { room: "garden" }],
        ["worker_notebook_append", { after: 1 }],
        ["worker_notebook_read", { book_id: "x".repeat(129) }],
        ["worker_notebook_read", { after: 0 }],
        ["worker_notebook_read", { limit: 0 }],
        ["worker_notebook_read", { limit: 65_536 }],
        ["worker_notebook_read", { room: "garden" }],
        ["worker_notebook_read", { familiar: "gull" }],
        ["familiar_continuity_read", { before: 0 }],
        ["familiar_continuity_read", { before: null }],
        ["familiar_continuity_read", { limit: null }],
        ["familiar_continuity_prune", { keep_latest: null }],
        ["set_room_state", { embodied_spirit: undefined }],
        ["hallway_create", { allowed_rooms: [] }],
        ["hallway_read", { after: 3 }],
        ["lessons", { family: "project" }],
        ["lessons", { include_inactive: "true" }],
        ["update_lesson", { patch: {} }],
        ["update_lesson", { patch: { archive: false } }],
        ["update_lesson", { patch: { archive: "yes" } }],
        ["update_lesson", { patch: { authority_state: "active" } }],
        ["update_lesson", { patch: { superseded_by: 1 } }],
        ["giga_promote_memory", { target: { kind: "coding_lesson", title: "Tide", body: "Turned" } }],
        ["orihon", { mode: "range" }],
        ["orihon", { mode: "unfold", level: 1, first: 0, start: 0 }],
        ["orihon", { mode: "search" }],
        ["orihon", { mode: "search", query: "tide", start: 0 }],
        ["orihon", { query: "tide" }],
        ["orihon_status", { mode: "fold" }],
        ["orihon", { mode: "recent", start: 0 }],
        ["orihon_record", { text: "x".repeat(65_537) }],
        ["orihon_record", { origin: { harness: "omp" } }],
        ["orihon_record", { origin: { harness: "omp", harness_session_id: "s", recorded_at: "2026-12-26T13:55:00Z" } }],
        ["wake", { session: "s" }],
        ["orihon_fold_view", { target_bytes: 4_097 }],
        ["orihon_fold_view", { target_bytes: 0 }],
        ["orihon_fold_view", { tail_units: 65_536 }],
        ["structural_check", { function_lines: 0 }],
        ["structural_check", { file_lines: 65_536 }],
        ["active_project", { session_id: "" }],
        ["set_active_project", { project: undefined }],
        ["lessons_evaluate", { project_session_id: "" }],
        ["lessons_evaluate", { surfaces: [{ surface: "tool", name: "read", path: null }] }],
        ["lessons_evaluate", { session_id: "x".repeat(129) }],
        ["lessons_evaluate", { project: "The Harbour" }],
        ["lessons_evaluate", { surfaces: [] }],
        ["lessons_evaluate", { surfaces: Array(17).fill({ surface: "prose", text: "tide" }) }],
        ["lessons_evaluate", { surfaces: [{ surface: "prose", text: "tide", path: "tide.md" }] }],
        ["lessons_evaluate", { surfaces: [{ surface: "tool", name: "Edit", text: "tide" }] }],
        ["quest_report", { report: { kind: "progress", body: "Lit", lease_token: digest } }],
        ["spell_upsert", { scope: "house" }],
        ["spell_casts", { limit: 65_536 }],
    ];

    for (const [name, change] of refused) {
        expect(() => parseTool(name, { ...organArgs(name), ...change }), `${name} ${JSON.stringify(change)}`).toThrow();
    }
});

test("an Orihon search, an even fold budget and a full batch without paths or a project are accepted", () => {
    const search = { mode: "search", query: "tide", limit: 3 };
    const even = { budget_bytes: 2_048, target_bytes: 2_048, tail_units: 1 };
    const batch = {
        session_id: "s", project: null, turn: 4,
        surfaces: Array.from({ length: 16 }, () => ({ surface: "tool", name: "bash", path: null, text: "ls" })),
    };

    expect(parseTool("orihon", search) as object).toEqual({ type: "research", action: "orihon_read", ...search });
    const recent = { mode: "recent", harness: "antigravity", harness_session_id: "s" };
    expect(parseTool("orihon", recent) as object).toEqual({ type: "research", action: "orihon_read", ...recent });
    expect(() => parseTool("orihon", { ...recent, harness: "Claude Code" })).toThrow();
    expect(parseTool("orihon_fold_view", even) as object).toEqual({ type: "research", action: "orihon_fold_view", ...even });
    expect(parseTool("lessons_evaluate", batch) as object).toEqual({ type: "commons", action: "lessons_evaluate", ...batch });
});

test("OMP gets the whole catalog, MCP excludes harness controls and Antigravity gets only context", () => {
    const context = new Set(["recall", "prepare_context", "active_project", "set_active_project", "lessons_evaluate"]);
    const ompOnly = new Set([
        "orihon_fold_view", "orihon_record", "orihon_status",
        "restart_request", "restart_transition", "spirit_step", "structural_check", "worker_step",
    ]);
    for (const { name, surfaces } of catalog) {
        expect(surfaces, name).toEqual({ omp: true, mcp: !ompOnly.has(name), antigravity: context.has(name) });
    }
});

function parseScope(scope: unknown) {
    const patch = { trigger: { condition: ["tide"], trigger_scope: [scope] } };

    return parseTool("update_lesson", { ...organArgs("update_lesson"), patch });
}

test("trigger scopes admit a 64-character name mixing _ and -, and a glob of 256 characters, not bytes", () => {
    const tool = `a${"_-9".repeat(21)}`;

    for (const scope of [{ named_tool: tool }, { named_tool_path: { tool, glob: "é".repeat(256) } }]) {
        expect(parseScope(scope)).toMatchObject({ patch: { trigger: { trigger_scope: [scope] } } });
    }
});

test("trigger scopes refuse malformed tool names, globs and shapes", () => {
    const glob = "**/*.wgsl";
    const names = ["", "Edit", "edit write", "../../bad", "_edit", "1edit", "édit", "edit\n", "tool:edit", "a".repeat(65)];
    const globs = ["", " \t", "a\0b", "x".repeat(257), null, [glob]];

    for (const scope of [
        ...names.flatMap(name => [{ named_tool: name }, { named_tool_path: { tool: name, glob } }]),
        ...globs.map(glob => ({ named_tool_path: { tool: "edit", glob } })),
        "edit", "tool:edit", null, {}, { named_tool: { tool: "edit", glob } }, { named_tool_path: "edit" },
        { named_tool_path: { tool: "edit" } }, { named_tool_path: { glob } }, { named_tool_path: { tool: "edit", glob, path: "a.wgsl" } },
        { named_tool: "edit", named_tool_path: { tool: "edit", glob } },
    ]) expect(() => parseScope(scope), JSON.stringify(scope)).toThrow(z.ZodError);
});

/** A chain of objects whose innermost value sits at the given depth. */
function nested(depth: number): unknown {
    let value: unknown = 1;

    for (let level = 0; level < depth; level++) value = { next: value };

    return value;
}

const wide = (count: number) => Object.fromEntries(Array.from({ length: count }, (_, index) => [`key-${index}`, index]));
// The root, four lists and their items.
const nodes = (last: number) => ({ a: Array(64).fill(0), b: Array(64).fill(0), c: Array(64).fill(0), d: Array(last).fill(0) });

const withinLimits: Record<string, unknown> = {
    "an empty object": {},
    "depth 8": nested(8),
    "64 entries": wide(64),
    "256 values": nodes(59),
    "a 128-byte key": { ["é".repeat(64)]: true },
    "a 4096-byte string": { note: "é".repeat(2_048) },
    "a __proto__ key": JSON.parse('{"__proto__":{"ink":1}}'),
};
const beyondLimits: Record<string, unknown> = {
    "a list": [1],
    "null": null,
    "depth 9": nested(9),
    "65 entries": wide(65),
    "65 items": { list: Array(65).fill(0) },
    "257 values": nodes(60),
    "an empty key": { "": 1 },
    "a 129-byte key": { ["é".repeat(64) + "x"]: true },
    "a 4097-byte string": { note: "é".repeat(2_048) + "x" },
    "a lone surrogate": { note: "\ud800" },
};

for (const [label, values] of Object.entries(withinLimits)) {
    test(`design values and spell JSON text accept ${label}`, () => {
        const json = JSON.stringify(values);
        const args = { ...organArgs("design_doc_write"), values, provenance: values };
        const design = parseTool("design_doc_write", args) as unknown as Record<"values" | "provenance", unknown>;

        expect(JSON.stringify(design.values)).toBe(json);
        expect(JSON.stringify(design.provenance)).toBe(json);
        expectSpellAcceptance(json);
    });
}

for (const [label, values] of Object.entries(beyondLimits)) {
    test(`design values and spell JSON text refuse ${label}`, () => {
        expectDesignRefusal(values);
        expectSpellRefusal(JSON.stringify(values));
    });
}

function expectSpellAcceptance(json: string): void {
    const { definition } = organCommands.spell_upsert;
    const { scorecard } = organCommands.spell_eval_record;
    const schemas = { inputsSchema: json, reportSchema: json };

    expect(parseTool("spell_upsert", { definition: { ...definition, ...schemas } })).toMatchObject({ definition: schemas });
    expect(parseTool("spell_eval_record", {
        ...organArgs("spell_eval_record"), scorecard: { ...scorecard, evidence: json },
    })).toMatchObject({ scorecard: { evidence: json } });
}

function expectSpellRefusal(json: string): void {
    const { definition } = organCommands.spell_upsert;
    const { scorecard } = organCommands.spell_eval_record;

    expect(() => parseTool("spell_upsert", { definition: { ...definition, inputsSchema: json } })).toThrow(z.ZodError);
    expect(() => parseTool("spell_upsert", { definition: { ...definition, reportSchema: json } })).toThrow(z.ZodError);
    expect(() => parseTool("spell_eval_record", {
        ...organArgs("spell_eval_record"), scorecard: { ...scorecard, evidence: json },
    })).toThrow(z.ZodError);
}

function expectDesignRefusal(value: unknown): void {
    for (const field of ["values", "provenance"]) {
        const args = { ...organArgs("design_doc_write"), [field]: value };

        expect(() => parseTool("design_doc_write", args)).toThrow(z.ZodError);
        expect(clientCommand.safeParse({ type: "library", action: "design_doc_write", ...args }).success).toBeFalse();
    }
}

test("design values refuse everything JSON.stringify would drop, change or choke on", () => {
    const circular: Record<string, unknown> = {};
    circular.self = { list: [circular] };

    for (const value of [
        NaN, Infinity, -Infinity, undefined, 1n, () => 1, Symbol("ink"), new Date(0), new Map([["ink", 1]]),
        Array(1), Object.assign([1], { ink: 1 }), { [Symbol("ink")]: 1 }, { get ink() { return 1; } },
        Object.assign(Array(1), { extra: 1 }),
        Object.defineProperty([1], 0, { get: () => 1 }),
        { toJSON: () => "ink" }, circular,
    ]) {
        expectDesignRefusal({ value });
        expectDesignRefusal({ list: [value] });
    }

    expectDesignRefusal(circular);
});

test("spell JSON text refuses text that is not finite JSON", () => {
    for (const json of ["note", "{", '"note"', "7", '{"trials":1e999}', "[".repeat(65_536)]) expectSpellRefusal(json);
});

test("an issued design command is a frozen copy that leaves the caller's values alone", () => {
    const color = { ink: "#102030" };
    const command = parseTool("design_doc_write", { ...organArgs("design_doc_write"), values: { color } });
    color.ink = "#ffffff";

    expect(command).toMatchObject({ values: { color: { ink: "#102030" } } });
    expect(Reflect.set((command as unknown as { values: { color: object } }).values.color, "ink", "#ffffff")).toBeFalse();
});

test("issuing a command ends on cyclic and very deep values", () => {
    const entry = tool("echo", "Echo", shared, { type: "echo" }, z.strictObject({ value: z.unknown() }));
    const circular: Record<string, unknown> = {};
    circular.self = circular;

    for (const value of [circular, nested(100_000)]) {
        entry.command(entry.schema.parse({ value }));
        expect(Object.isFrozen(value)).toBeTrue();
    }
});

test("tool schemas carry no references and show design fields as bounded objects", () => {
    for (const { name, schema } of catalog) {
        const json = z.toJSONSchema(schema, { target: "draft-7", io: "input" });

        expect(JSON.stringify(json), name).not.toContain('"$ref"');

        if (name !== "design_doc_write") continue;

        for (const field of ["values", "provenance"]) {
            expect(json.properties?.[field]).toMatchObject({ type: "object", maxProperties: 64 });
            expect(json.required).not.toContain(field);
        }
    }
});

test("tools fill the target kind and defaults the wire requires", () => {
    const target = { title: "Tide", body: "Turned" };

    expect(parseTool("giga_promote_memory", { candidate_id: 1, target })).toEqual({
        type: "research", action: "giga_promote", candidate_id: 1, target: { kind: "memory", ...target },
    });
    expect(parseTool("spell_casts", {})).toEqual({ type: "magic", action: "spell_casts_list", limit: 50 });
    expect(parseTool("spell_casts", { limit: 65_535 })).toMatchObject({ limit: 65_535 });
});

test("raw commands cannot mix actions, scopes, events or numeric widths", () => {
    for (const raw of [
        { type: "subscribe", topic: "all" }, { type: "unsubscribe", topic: "chat", room: "study" },
        { type: "recall_query", query: "light", limit: 0 }, { type: "recall_query", query: "light", action: undefined },
        { type: "prepare_context", query: "light", max_bytes: 65_536 }, { type: "docket", action: "claim", quest_id: 1, attempt_id: 2 },
        { type: "docket_settle_item", quest_id: 1, item_id: 2, verdict: "met" },
        { type: "restart", action: "request", reason: "Restart", proof_digest: digest },
        { type: "worker_step", event: "reopen", instance_id: uuid }, { type: "spirit_step", event: "retire", target_room: "house" },
        { type: "hallway_knock_create", target_room: "all", prompt: "Wake", ttl_secs: 1 },
    ]) expect(clientCommand.safeParse(raw).success).toBeFalse();
});
