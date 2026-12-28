import type { ClientCommand } from "../src/catalog.ts";

const uuid = "abcde123-0000-0000-0000-000000000002";
const rep = { number: 1, occurred_on: "2026-02-03", how_it_went: "Low water", portal_pull: "Late light", lighter: "A walk" };

/** Every organ tool with the exact command it must put on the wire. */
export const organCommands = {
    wake: { type: "continuity", action: "wake" },
    sleep: { type: "continuity", action: "sleep", body: "The lamp is trimmed." },
    anamnesis: { type: "continuity", action: "anamnesis_read", mode: "consult", query: "harbour", limit: 3 },
    anamnesis_write: {
        type: "continuity", action: "anamnesis_write", operation: "add", title: "Low tide", kind: "cycle",
        fidelity: "raw_material", activation: "fork", ramp: "The harbour goes quiet", seed_rep: rep,
    },
    thread_memories: { type: "continuity", action: "thread_memories", thread: "harbour", memory_ids: [1, 2] },
    unthread_memories: { type: "continuity", action: "unthread_memories", thread: "harbour", reason: "Mistake", memory_ids: [2] },

    canon_read: { type: "library", action: "canon_read", selector: { by: "subject", subject: "reader" }, include_history: true },
    design_doc: { type: "library", action: "design_doc_read", system: "Harbour", doc_type: "token" },
    design_doc_write: {
        type: "library", action: "design_doc_write", system: "Harbour", doc_type: "token", name: "Ink",
        values: { color: { ink: "#102030" }, steps: [1, 1.5, null, true] },
    },
    spellbook_write: { type: "library", action: "spellbook_write", scope: "study", page: {
        version: 1, collective: "Lamplighters",
        familiars: [{ id: "gull", name: "Gull", aliases: ["Scout"], lane: "smol-scout", description: "Survey the shore." }],
    } },
    familiar_status: { type: "library", action: "familiar_status" },
    worker_notebook_append: {
        type: "library", action: "worker_notebook_append", book_id: "Harbour notes", familiar: "gull", body: "The tide is turning.",
    },
    worker_notebook_read: { type: "library", action: "worker_notebook_read", book_id: "Harbour notes", after: 1, limit: 150 },
    familiar_continuity_read: { type: "library", action: "familiar_continuity_read", familiar_id: "gull", limit: 10 },
    familiar_continuity_write: { type: "library", action: "familiar_continuity_write", familiar_id: "gull", kind: "craft", body: "Keep the hull dry." },
    familiar_continuity_prune: { type: "library", action: "familiar_continuity_prune", familiar_id: "gull", keep_latest: 1 },
    room_state: { type: "library", action: "room_state_read" },
    set_room_state: { type: "library", action: "room_state_set", embodied_spirit: "Wick" },
    recall_policy: { type: "library", action: "recall_policy_read" },
    set_recall_policy: { type: "library", action: "recall_policy_set", mode: "auto" },

    hallway_create: { type: "commons", action: "hallway_create", hallway: "tide", allowed_rooms: ["study"] },
    hallway_join: { type: "commons", action: "hallway_join", hallway: "tide" },
    hallway_read: { type: "commons", action: "hallway_read", hallway: "tide", thread: "2026-02-03", acknowledge: true },
    hallway_inbox: { type: "commons", action: "hallway_inbox" },
    hallway_knock_policy: { type: "commons", action: "hallway_knock_policy_set", from_room: "garden", allow: true },
    active_project: { type: "commons", action: "active_project", session_id: "door-session" },
    set_active_project: { type: "commons", action: "set_active_project", session_id: "door-session", project: "harbour" },
    lessons: { type: "commons", action: "lessons_query", family: "coding", tag: "tide", limit: 5 },
    update_lesson: {
        type: "commons", action: "lesson_update", target: { family: "coding", id: 1, expected_title: "Moor" },
        patch: { trigger: {
            condition: ["tide"], urgency: "remind",
            trigger_scope: [
                "text", { named_tool: "familiar_dispatch" }, { named_tool_path: { tool: "edit", glob: "**/*.{ts,tsx,wgsl}" } },
            ],
        } },
    },
    delete_lesson: { type: "commons", action: "lesson_delete", family: "coding", id: 1, expected_title: "Moor" },

    structural_check: {
        type: "commons", action: "structural_check", path: "port.ts", source: "\nfunction sail() {\n  return 1;\n}\n",
        function_lines: 2, project: "harbour",
    },
    lessons_evaluate: {
        type: "commons", action: "lessons_evaluate", session_id: "door-session", project: "harbour",
        surfaces: [{ surface: "tool", name: "edit", path: "shaders/tide.wgsl", text: "let tide = 1;" }, { surface: "prose", text: "Low tide" }],
    },
    giga_candidate_list: { type: "research", action: "giga_candidate_list", state: "pending", before: 9 },
    giga_health: { type: "research", action: "giga_health" },
    giga_queue_maintenance: { type: "research", action: "giga_queue_maintenance", operation: "check" },
    giga_promote_memory: {
        type: "research", action: "giga_promote", candidate_id: 1, note: "Kept",
        target: { kind: "memory", title: "Tide", body: "The tide turned." },
    },
    giga_promote_coding_lesson: {
        type: "research", action: "giga_promote", candidate_id: 1,
        target: { kind: "coding_lesson", slug: "door-bounds", title: "Bounds", body: "Check them.", tags: ["loops"] },
    },
    giga_promote_project_lesson: {
        type: "research", action: "giga_promote", candidate_id: 1,
        target: { kind: "project_lesson", project: "harbour", slug: "door-berth", title: "Berth", body: "Moor first." },
    },
    orihon: { type: "research", action: "orihon_read", mode: "view" },
    orihon_status: { type: "research", action: "orihon_status" },
    orihon_record: { type: "research", action: "orihon_record", text: "User: Is the lamp lit?\nAssistant: It is." },
    orihon_fold_view: { type: "research", action: "orihon_fold_view", budget_bytes: 4_096, target_bytes: 2_048, tail_units: 1 },
    task_orihon_sweep: { type: "research", action: "task_orihon_sweep" },
    familiar_propose: { type: "research", action: "familiar_propose", familiar_id: "gull", book_id: "Harbour notes", summary: "Verify tides before cast." },

    quest_board: { type: "quests", action: "quest_board", states: [], limit: 5 },
    quest_evidence: { type: "quests", action: "quest_evidence", quest_id: 1, after_item: 2 },
    quest_report: {
        type: "quests", action: "quest_report", quest_id: 1, attempt_id: 1, report: { kind: "progress", body: "Wick cut" },
    },

    spell_list: { type: "magic", action: "spell_list", scope: "house" },
    spell_upsert: {
        type: "magic", action: "spell_upsert", enabled: true,
        definition: {
            id: "door-survey", version: "1.0.0", class: "map-reduce", purpose: "Survey the doors", gitSha: "abc1234",
            inputsSchema: '{"type":"object"}', proofCheckers: ["file-quote"], bounceCap: 2,
            roles: { finder: { tier: "door-scout", tools: ["read"], promptFile: "finder.md" } },
        },
    },
    spell_casts: { type: "magic", action: "spell_casts_list", limit: 10 },
    spell_tier_chains: { type: "magic", action: "spell_tier_chains_list" },
    spell_tier_chain_upsert: {
        type: "magic", action: "spell_tier_chain_upsert", tier: "door-scout", chain: ["provider/a", "provider/b"], strict_models: false,
    },
    spell_eval_record: {
        type: "magic", action: "spell_eval_record", eval_id: uuid, spell_id: "door-survey", git_sha: "abc1234",
        scorecard: {
            fidelityOk: true, coverageOk: true, fallbackOk: true, trials: 3, minTrials: 3,
            recallBps: 9_000, baseRecallBps: 8_000, fpBps: 5, baseFpBps: 5, evidence: '{"note":"steady"}',
        },
    },
    spell_eval_latest: { type: "magic", action: "spell_eval_latest", spell_id: "door-survey" },
} satisfies Record<string, ClientCommand>;

export type OrganTool = keyof typeof organCommands;

/** The arguments a caller gives a tool: its command without the wire tags. */
export function organArgs(name: OrganTool): Record<string, unknown> {
    const { type, action, ...args } = organCommands[name];

    return args;
}
