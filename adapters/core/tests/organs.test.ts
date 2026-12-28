import { afterAll, describe, expect, test } from "bun:test";
import { parseTool } from "../src/catalog.ts";
import { HostClient } from "../src/client.ts";
import type { ServerResponse } from "../src/wire.ts";
import { organArgs, organCommands, type OrganTool } from "./organ-commands.ts";

const { SANDBOX_URL: url = "", SANDBOX_TOKEN: token = "", SANDBOX_MODE: mode } = process.env;

if (!url || !token || (mode !== "postgres" && mode !== "vault")) throw new Error("Run under verify_doors.sh");

type OrganReply = Extract<ServerResponse, { action: string }>;

const names = Object.keys(organCommands) as OrganTool[];
const vaultTools: OrganTool[] = ["room_state", "recall_policy", "set_recall_policy", "orihon", "orihon_status", "orihon_record", "orihon_fold_view", "structural_check"];
const study = new HostClient({ url, token, room: "study", operator: "reader" });
const garden = new HostClient({ url, token, room: "garden", operator: "reader" });
const called = new Set<string>();

afterAll(() => {
    study.close();
    garden.close();
});

type ReplyAction<N extends OrganTool> = N extends "set_active_project" ? "active_project" : (typeof organCommands)[N]["action"];
async function ask<N extends OrganTool>(
    host: HostClient, name: N, args: Record<string, unknown> = organArgs(name),
): Promise<OrganReply & { action: ReplyAction<N> }> {
    const { type } = organCommands[name];
    const action = name === "set_active_project" ? "active_project" : organCommands[name].action;
    const reply = await host.request(parseTool(name, args));

    if (!("action" in reply) || reply.type !== type || reply.action !== action) throw new Error(`Wrong reply to ${name}`);

    called.add(name);

    return reply as OrganReply & { action: ReplyAction<N> };
}

async function remember(args: Record<string, unknown>, host = study): Promise<string> {
    const reply = await host.request(parseTool("remember", args));

    if (reply.type !== "remember_write") throw new Error("Memory was not written");

    return reply.id;
}

// The garden keeps these turns out of the study, where the adapter tests run.
test("a room's Orihon mode decides what is archived, folded and found", async () => {
    const setMode = (mode: string) => garden.request(parseTool("orihon_mode", { mode }));
    const record = (text: string) => ask(garden, "orihon_record", { text });
    const search = { mode: "search", query: "tinwhistle", limit: 5 };

    const { end } = await ask(garden, "orihon");
    expect((await ask(garden, "orihon_status")).mode).toBe("off");
    await expect(record("Nobody keeps this")).rejects.toMatchObject({
        failure: { class: "precondition_failed", code: "orihon_off" },
    });
    expect((await ask(garden, "orihon")).end).toBe(end);

    // The Host refuses to set the mode a room already has.
    await setMode("log");

    try {
        expect((await ask(garden, "orihon_status")).mode).toBe("log");
        const first = "User: Who plays the tinwhistle?\nAssistant: The harbour master.";
        const second = "User: And the drum?\nAssistant: Nobody yet.";
        expect(await record(first)).toMatchObject({ seq: end, folded_nodes: 0 });
        expect((await record(second)).seq).toBe(end + 1);
        await expect(ask(garden, "orihon_fold_view")).rejects.toMatchObject({ failure: { class: "precondition_failed" } });

        const range = { mode: "range", limit: 1 };
        const page = await ask(garden, "orihon", { ...range, start: end });
        expect(page.next).toBe(end + 1);
        expect(page.entries).toEqual([expect.objectContaining({ kind: "unit", seq: end, text: first })]);
        const last = await ask(garden, "orihon", { ...range, start: page.next });
        expect(last.next).toBeNull();
        expect(last.entries).toEqual([expect.objectContaining({ kind: "unit", seq: end + 1, text: second })]);

        expect((await ask(garden, "orihon", search)).entries).toEqual([
            { kind: "unit", seq: end, text: expect.stringContaining("tinwhistle"), recorded_at: expect.any(String) },
        ]);
        expect((await ask(study, "orihon", search)).entries).toEqual([]);

        await setMode("fold");
        const text = "User: Then a song.\nAssistant: At high water.";
        const folded = await record(text);
        expect(folded.folded_nodes).toBeGreaterThan(0);

        const view = await ask(garden, "orihon_fold_view");
        expect(view.end).toBe(end + 3);
        expect(view.cut).toBe(end + 2);
        expect(view.prefix).toContain("tinwhistle");
        expect(view.tail).toEqual([expect.objectContaining({ kind: "unit", seq: folded.seq, text })]);

        let covered = 0;
        for (const { first, last } of view.folded_spans) {
            expect(first).toBe(covered);
            covered = last + 1;
        }
        expect(covered).toBe(view.cut);
    } finally {
        await setMode("off");
    }
});

test("both backends check complete source without trimming line numbers or reopening old debt", async () => {
    const result = await ask(study, "structural_check");
    expect(result.retry).toBe(true);
    expect(result.message).toContain("port.ts");
    expect(result.message).toContain("sail");
    expect(result.message).toMatch(/2[-–:]4/);
    expect(result.message).toContain("harbour");

    const { source } = organCommands.structural_check;
    const unchanged = await ask(study, "structural_check", {
        ...organArgs("structural_check"), before: source, source: `// tide\n${source}`,
    });
    expect(unchanged).toMatchObject({ retry: false, message: "" });
});

test("quiet suppresses recalled evidence without losing the room or turn, and auto restores it", async () => {
    const query = "amberpetrel";
    const payload = "The lantern is under the port bench.";
    await remember({ kind: "memory", scope: { scope: "private" }, title: query, body: payload });
    const prepare = async () => {
        const reply = await study.request(parseTool("prepare_context", { query, max_bytes: 2048 }));
        if (reply.type !== "context_prepared") throw new Error("Expected prepared context");
        return reply.text;
    };

    expect((await ask(study, "recall_policy")).policy.requested_mode).toBe("auto");
    expect(await prepare()).toContain(payload);
    try {
        expect((await ask(study, "set_recall_policy", { mode: "quiet" })).policy.requested_mode).toBe("quiet");
        expect((await ask(study, "recall_policy")).policy.requested_mode).toBe("quiet");
        const quiet = await prepare();
        expect(quiet).toContain("study");
        expect(quiet).toContain(query);
        expect(quiet).not.toContain(payload);
    } finally {
        expect((await ask(study, "set_recall_policy", { mode: "auto" })).policy.requested_mode).toBe("auto");
    }
    expect(await prepare()).toContain(payload);
});

describe.if(mode === "vault")("a Vault House", () => {
    test("a commons write never turns into a local Vault note", async () => {
        const note = { kind: "memory", scope: { scope: "private" }, body: "sandalwoodsignal" };
        const id = await remember({ ...note, title: "Vault local" });
        await expect(remember({ ...note, room: "house", title: "Vault commons" })).rejects.toMatchObject({
            failure: { class: "configuration", code: "postgres_required" },
        });
        const reply = await study.request(parseTool("recall", { query: note.body }));
        if (reply.type !== "recall") throw new Error("Expected recall");
        expect(reply.hits).toEqual([expect.objectContaining({ id, title: "Vault local" })]);
    });

    for (const name of names.filter(name => !vaultTools.includes(name))) {
        test(`${name} says it needs Postgres`, async () => {
            await expect(study.request(parseTool(name, organArgs(name)))).rejects.toMatchObject({
                failure: { class: "configuration", code: "postgres_required" },
            });
        });
    }

    test("room state has no operator in a Vault House", async () => {
        expect((await ask(study, "room_state")).state).toEqual({
            room: "study", operator: null, operator_name: null, embodied_spirit: null, lifecycle: "active",
        });
    });
});

describe.if(mode === "postgres")("a Postgres House", () => {
    test("house memories cross rooms but room-local company notes do not", async () => {
        const note = { kind: "memory", scope: { scope: "company" }, body: "copperfinch" };
        const local = await remember({ ...note, title: "Local" });
        const shared = await remember({ ...note, room: "house", title: "Shared" });
        for (const client of [study, garden]) {
            const reply = await client.request(parseTool("recall", { query: "copperfinch" }));
            if (reply.type !== "recall") throw new Error("Expected recall");
            const ids = reply.hits.map(hit => hit.id);
            expect(ids).toContain(shared);
            expect(ids.includes(local)).toBe(client === study);
        }
    });

    test("a boat, a thread and a Cabinet cycle come back as they were written", async () => {
        const note = { kind: "memory", scope: { scope: "private" }, body: "A brasswhistle marks the tide." };
        const first = Number(await remember({ ...note, title: "Flood", event_date: "2026-01-01" }));
        const second = Number(await remember({ ...note, title: "Ebb", event_date: "2026-01-02" }));
        const thread = "door harbour";

        const joined = await ask(study, "thread_memories", { thread, memory_ids: [first, second] });
        expect(joined.memories.map(m => [m.id, m.already_member, m.linked_after])).toEqual([
            [first, false, null], [second, false, first],
        ]);

        await study.request(parseTool("amend_memory", { target_id: first, changed: "Now at low tide." }));
        const recall = await study.request(parseTool("recall", { query: "brasswhistle", include_neighbors: true }));

        if (recall.type !== "recall") throw new Error("Expected recall");

        expect(recall.hits.find(hit => hit.id === String(first))?.amendments).toEqual(["Now at low tide."]);
        expect(recall.hits.find(hit => hit.id === String(second))).not.toHaveProperty("amendments");
        expect(recall.hits.find(hit => hit.id === String(first))?.neighbors).toMatchObject([
            { thread, direction: "next", neighbor_id: second },
        ]);

        const left = await ask(study, "unthread_memories", { thread, reason: "Joined by mistake", memory_ids: [second] });
        expect(left.memories).toMatchObject([{ id: second, was_member: true }]);

        const slept = await ask(study, "sleep");
        const woke = await ask(study, "wake");
        expect(woke.boat).toMatchObject({ id: slept.memory_id, room: "study", operator: "reader", body: "The lamp is trimmed." });

        const drawer = await ask(study, "anamnesis_write");
        const rep = {
            number: 2, occurred_on: "2026-02-04", how_it_went: "High water", portal_pull: "Early light", lighter: "A longer walk",
        };
        const append = { operation: "append_rep", title: "Low tide", rep, source_paths: ["log/tide.md"] };
        expect(await ask(study, "anamnesis_write", append)).toMatchObject({ drawer_id: drawer.drawer_id, rep_number: 2 });

        const counsel = await ask(study, "anamnesis");
        expect(counsel.entries).toMatchObject([{
            id: drawer.drawer_id, owner: "study", reps: [{ number: 1 }, { number: 2, source_path: "log/tide.md" }],
        }]);
    });

    test("canon, designs, the spellbook and room identity keep their authored values", async () => {
        const canon = await study.request(parseTool("canon_write", {
            owner: "study", name: "Glass tower", entity_type: "place", summary: "The old beacon", scope: { scope: "company" },
        }));

        if (canon.type !== "canon_write") throw new Error("Canon was not written");

        const found = await ask(study, "canon_read", { selector: { by: "id", id: canon.id } });
        expect(found.entities).toMatchObject([{ id: canon.id, owner: "study", summary: "The old beacon", authority: "active" }]);

        const { id } = await ask(study, "design_doc_write");
        const designs = await ask(study, "design_doc");
        expect(designs.documents).toMatchObject([{ id, values: organCommands.design_doc_write.values }]);
        expect(designs.taxonomy).toEqual([{ doc_type: "token", count: 1 }]);

        const gardenPage = (await ask(garden, "familiar_status")).effective;
        expect((await ask(study, "spellbook_write")).effective).toEqual(organCommands.spellbook_write.page);
        expect((await ask(study, "familiar_status")).effective).toEqual(organCommands.spellbook_write.page);
        expect((await ask(garden, "familiar_status")).effective).toEqual(gardenPage);

        const { state } = await ask(study, "set_room_state");
        expect(state).toMatchObject({ room: "study", operator: "reader", embodied_spirit: "Wick", lifecycle: "active" });
        expect((await ask(study, "room_state")).state).toEqual(state);
    });

    test("notebook pages follow entry IDs and stay inside the current room and book", async () => {
        const { book_id, familiar, body } = organCommands.worker_notebook_append;
        const first = await ask(study, "worker_notebook_append");
        await ask(garden, "worker_notebook_append", { book_id, body: "Garden only" });
        await ask(study, "worker_notebook_append", { book_id: "Another book", body: "Other book" });
        const second = await ask(study, "worker_notebook_append", { book_id, body: "High tide" });

        const page = await ask(study, "worker_notebook_read", { book_id, limit: 1 });
        expect(page).toMatchObject({ more: true, entries: [{ entry_id: first.entry_id, familiar, body }] });
        const next = await ask(study, "worker_notebook_read", { book_id, after: page.entries[0].entry_id, limit: 150 });
        expect(next).toMatchObject({ more: false, entries: [{ entry_id: second.entry_id, familiar: null, body: "High tide" }] });
        expect((await ask(garden, "worker_notebook_read", { book_id })).entries.map(entry => entry.body)).toEqual(["Garden only"]);
    });

    test("a Hallway counts only what the other room has not read", async () => {
        const hallway = "door-tide";
        const inbox = async () => (await ask(study, "hallway_inbox")).hallways.find(entry => entry.hallway === hallway);

        await ask(garden, "hallway_create", { hallway, allowed_rooms: ["study"] });
        expect((await inbox())?.joined).toBe(false);
        await ask(study, "hallway_join", { hallway });
        await garden.request(parseTool("hallway_post", { hallway, body: "The bell rang." }));
        expect(await inbox()).toMatchObject({ joined: true, unread: 1 });

        const read = await ask(study, "hallway_read", { hallway, acknowledge: true });
        expect(read).toMatchObject({ more: false, messages: [{ from_room: "garden", thread: null, body: "The bell rang." }] });
        expect((await inbox())?.unread).toBe(0);

        expect(await ask(study, "hallway_knock_policy")).toMatchObject({ from_room: "garden", allow: true });
        const knock = await garden.request(parseTool("hallway_knock_create", { target_room: "study", prompt: "Look up.", ttl_secs: 60 }));

        if (knock.type !== "hallway_knock_create") throw new Error("Knock was not created");

        const { knocks } = await ask(study, "hallway_inbox");
        expect(knocks).toMatchObject([{ knock_id: knock.knock_id, from_room: "garden" }]);
    });

    test("a lesson changes and disappears only under its current title", async () => {
        const id = Number(await remember({ kind: "lesson", family: "coding", slug: "door-moor", title: "Moor", body: "Tie up first.", tags: ["tide"] }));
        const target = { family: "coding", id, expected_title: "Moor" };
        const { trigger } = organCommands.update_lesson.patch;
        const tag = "familiar-role:verifier";
        const rule = "Tie the bow first.";
        const patch = { title: "Moor early", rule, trigger, tags: ["tide", tag] };

        expect((await ask(study, "lessons")).lessons).toMatchObject([{
            id, scope: "study", title: "Moor", tags: ["tide"], rule: null, authority_state: "active", superseded_by: null,
        }]);
        expect((await ask(study, "update_lesson", { target, patch })).lesson).toMatchObject({ id, title: "Moor early", rule, trigger });

        const tagged = await ask(study, "lessons", { family: "coding", tag });
        expect(tagged.lessons).toMatchObject([{ id, tags: expect.arrayContaining(["tide", tag]) }]);
        const renamed = { ...target, expected_title: "Moor early" };
        const broken = { ...trigger, trigger_scope: [{ named_tool_path: { tool: "edit", glob: "**/*.{ts" } }] };
        await expect(ask(study, "update_lesson", { target: renamed, patch: { trigger: broken } })).rejects.toMatchObject({
            failure: { class: "invalid_input", code: "invalid_lesson_request" },
        });
        expect((await ask(study, "lessons", { family: "coding", ids: [id] })).lessons).toMatchObject([{ id, rule, trigger }]);

        await expect(study.request(parseTool("delete_lesson", target))).rejects.toThrow();
        await ask(study, "delete_lesson", renamed);
        expect((await ask(study, "lessons", { family: "coding", ids: [id] })).lessons).toEqual([]);
    });

    test("a path-scoped lesson fires on the edited file it names and nowhere else", async () => {
        const lesson = { family: "coding", title: "Gulls", body: "Name the bird." };
        const id = Number(await remember({ kind: "lesson", slug: "door-gulls", ...lesson }, garden));
        await ask(garden, "update_lesson", {
            target: { family: "coding", id, expected_title: lesson.title },
            patch: {
                trigger: { condition: ["quickgull"], trigger_scope: [{ named_tool_path: { tool: "edit", glob: "**/*.wgsl" } }], urgency: "block" },
            },
        });
        const evaluate = (host: HostClient, path: string) => ask(host, "lessons_evaluate", {
            session_id: crypto.randomUUID(), surfaces: [{ surface: "tool", name: "edit", path, text: "let quickgull = 1;" }],
        });

        expect(await evaluate(garden, "shaders/tide.wgsl")).toMatchObject({
            ast_unavailable: 0,
            fired: [{ lesson_id: id, ...lesson, urgency: "block", pattern_kind: "regex", matched_pattern: "quickgull", fires: 1 }],
        });
        expect((await evaluate(garden, "notes/tide.md")).fired).toEqual([]);
        expect((await evaluate(study, "shaders/tide.wgsl")).fired).toEqual([]);
    });

    test("GIGA candidates become a memory and two lessons, once each", async () => {
        const { candidates } = await ask(study, "giga_candidate_list", { state: "pending" });
        expect(candidates.map(c => c.proof_ids)).toEqual([["turn-a"], ["turn-a"], ["turn-a"]]);

        const [memory, coding, project] = candidates.map(c => c.candidate_id);
        const promote = (name: OrganTool, candidate_id: number) => ({ ...organArgs(name), candidate_id });

        const saved = await ask(study, "giga_promote_memory", promote("giga_promote_memory", memory));
        expect(saved).toMatchObject({ candidate_id: memory, record: { kind: "memory" } });
        const recall = await study.request(parseTool("recall", { query: "turned" }));
        if (recall.type !== "recall") throw new Error("Expected recall");
        const { title, body } = organCommands.giga_promote_memory.target;
        expect(recall.hits.find(hit => hit.id === String(saved.record.id))).toMatchObject({ title, excerpt: body });

        const code = await ask(study, "giga_promote_coding_lesson", promote("giga_promote_coding_lesson", coding));
        const berth = await ask(study, "giga_promote_project_lesson", promote("giga_promote_project_lesson", project));
        expect(code).toMatchObject({ candidate_id: coding, record: { kind: "lesson" } });
        expect(berth).toMatchObject({ candidate_id: project, record: { kind: "lesson" } });
        const codingPage = await ask(study, "lessons", { family: "coding", ids: [code.record.id] });
        expect(codingPage.lessons).toMatchObject([{ id: code.record.id, scope: "study", slug: "door-bounds", tags: ["loops"] }]);
        const projectPage = await ask(study, "lessons", { family: "project", project: "harbour", ids: [berth.record.id] });
        expect(projectPage.lessons).toMatchObject([{ id: berth.record.id, scope: "study", slug: "door-berth", project: "harbour" }]);
        expect((await ask(study, "set_active_project")).active_project).toBe("harbour");
        expect((await ask(study, "active_project")).active_project).toBe("harbour");
        expect((await ask(study, "active_project", { session_id: "door-other" })).active_project).toBeNull();
        await expect(study.request(parseTool("giga_promote_memory", promote("giga_promote_memory", memory)))).rejects.toMatchObject({
            failure: { class: "illegal_transition" },
        });

        const promoted = await ask(study, "giga_candidate_list", { state: "promoted" });
        expect(promoted.candidates.map(c => c.candidate_id)).toEqual([memory, coding, project]);
        expect((await ask(study, "giga_health")).dead_letter).toBe(0);
        expect((await ask(study, "giga_queue_maintenance")).deleted).toBe(0);
    });

    test("a claimed quest is reported by one room and settled by the other", async () => {
        const quest = (await ask(study, "quest_board", {})).quests.find(entry => entry.slug === "door-lamp");

        if (!quest) throw new Error("The seeded quest is not on the board");

        const { quest_id } = quest;
        const claim = await study.request(parseTool("docket_claim", { quest_id }));

        if (claim.type !== "docket" || claim.attempt_id === null) throw new Error("Claim has no attempt");

        const { attempt_id } = claim;
        const report = (host: HostClient, body: object) => ask(host, "quest_report", { quest_id, attempt_id, report: body });

        expect((await report(study, { kind: "progress", body: "Wick cut" })).outcome.kind).toBe("progress");
        expect((await report(study, { kind: "submit", summary: "Lamp lit" })).outcome.kind).toBe("submitted");

        const { items: [item] } = await ask(garden, "quest_evidence", { quest_id });
        const settled = await report(garden, { kind: "settle_item", item_id: item.item_id, verdict: "met" });
        expect(settled.outcome).toMatchObject({ kind: "reviewed", state: "settled" });

        const evidence = await ask(study, "quest_evidence", { quest_id });
        expect(evidence).toMatchObject({
            quest: { state: "settled", acceptance: { met: 1, pending: 0 } },
            attempts: [{ attempt_id, room: "study", summary: "Lamp lit" }],
            items: [{ criterion: "lit", verdict: "met" }], progress: [{ body: "Wick cut" }],
        });
    });

    test("a spell keeps its JSON text, tier, cast and derived eval verdict", async () => {
        const { spell } = await ask(study, "spell_upsert");
        expect(spell).toMatchObject({ scope: "study", enabled: true, definition: { id: "door-survey", bounceCap: 2 } });
        expect(JSON.parse(spell.definition.inputsSchema ?? "")).toEqual({ type: "object" });
        const inputsSchema = String.raw`{"type":"object","\u0074ype":"string"}`;
        const duplicate = parseTool("spell_upsert", { definition: { ...organCommands.spell_upsert.definition, inputsSchema } });
        expect(duplicate).toMatchObject({ definition: { inputsSchema } });
        await expect(study.request(duplicate)).rejects.toMatchObject({ failure: { class: "invalid_input", code: "invalid_command" } });
        expect((await ask(study, "spell_list", {})).spells).toContainEqual(spell);

        const { chain } = await ask(study, "spell_tier_chain_upsert");
        expect(chain.chain).toEqual(["provider/a", "provider/b"]);
        expect((await ask(study, "spell_tier_chains")).chains).toContainEqual(chain);

        const cast_id = crypto.randomUUID();
        await study.request(parseTool("spell_cast_evidence", {
            cast: {
                cast_id, spell_id: "door-survey", honesty: "primary", phase: "delivered", bounces: 1, target_digest: "a".repeat(64),
            },
            evidence: {
                manifest_targets: 2, covered: 2, not_covered: 0, findings: 0, bad_quotes: 0,
                verifier: { status: "passed", findings_sampled: 0, clean_sampled: 1 },
            },
        }));
        expect((await ask(study, "spell_casts", { spell_id: "door-survey" })).casts).toMatchObject([
            { cast_id, room: "study", decision: { outcome: "delivered" } },
        ]);

        const recorded = await ask(study, "spell_eval_record");
        expect(recorded.eval.verdict).toBe("allow");
        expect((await ask(study, "spell_eval_latest")).eval).toEqual(recorded.eval);
    });

    test("pruning a familiar keeps its newest notes and never touches the other room", async () => {
        const page = {
            version: 1, collective: "Lamplighters",
            familiars: [{ id: "gull", name: "Gull", lane: "smol-scout", description: "Survey.", persistent: true }],
        };
        await ask(study, "spellbook_write", { scope: "study", page });
        await ask(garden, "spellbook_write", { scope: "garden", page });
        const write = (host: HostClient, body: string, familiar_id = "gull") =>
            ask(host, "familiar_continuity_write", { familiar_id, kind: "craft", body });
        const first = await write(study, "Always verify door boundaries.");
        const second = await write(study, "Second check.", "Gull");
        const other = await write(garden, "Garden only.");
        const read = await ask(study, "familiar_continuity_read", { familiar_id: "gull", limit: 1 });
        expect(read).toMatchObject({ persistent: true, more: true, notes: [{ id: second.id }] });
        const older = await ask(study, "familiar_continuity_read", { familiar_id: "gull", before: second.id });
        expect(older).toMatchObject({ more: false, notes: [{ id: first.id, body: "Always verify door boundaries." }] });

        const third = await write(study, "Third check.");
        const prune = (keep_latest: number) => ask(study, "familiar_continuity_prune", { familiar_id: "gull", keep_latest });
        expect((await prune(2)).deleted).toBe(1);
        expect((await ask(study, "familiar_continuity_read")).notes.map(note => note.id)).toEqual([third.id, second.id]);
        expect((await prune(0)).deleted).toBe(2);
        expect((await ask(study, "familiar_continuity_read")).notes).toEqual([]);
        expect((await ask(garden, "familiar_continuity_read")).notes).toEqual([
            expect.objectContaining({ id: other.id, body: "Garden only." }),
        ]);
    });

    test("a task book survives a sweep when retained and has its own three-proposal limit", async () => {
        const book_id = "door-task-1";
        const text = "Keep task books isolated from room Orihon.";
        const { seq } = await ask(garden, "orihon_record", { book_id, text, retain: true });
        await ask(garden, "task_orihon_sweep");
        const book = await ask(garden, "orihon", { mode: "range", book_id, start: seq });
        expect(book.entries).toEqual([expect.objectContaining({ kind: "unit", seq, text })]);

        const propose = (book_id: string, summary: string) => ask(garden, "familiar_propose", { familiar_id: "gull", book_id, summary });
        expect((await propose(book_id, text)).remaining_for_book).toBe(2);
        expect((await propose(book_id, "Check the room.")).remaining_for_book).toBe(1);
        expect((await propose(book_id, "Check retention.")).remaining_for_book).toBe(0);
        await expect(propose(book_id, "One more.")).rejects.toMatchObject({
            failure: { class: "precondition_failed", code: "proposal_cap_reached" },
        });
        expect((await propose("door-task-2", "One more.")).remaining_for_book).toBe(2);
    });

    test("the full Postgres walkthrough exercises every organ tool", () => {
        expect([...called].sort()).toEqual([...names].sort());
    });

    test("every organ tool refuses a different operator", async () => {
        expect((await ask(study, "room_state")).state.room).toBe("study");
        const stranger = new HostClient({ url, token, room: "study", operator: "stranger" });
        try {
            for (const name of names) {
                await expect(stranger.request(parseTool(name, organArgs(name)))).rejects.toMatchObject({
                    failure: { class: "forbidden" },
                });
            }
        } finally {
            stranger.close();
        }
    });
});
