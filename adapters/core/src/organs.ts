import { z } from "zod/v4";
import {
    calendarDate, designDocType, designFields, evalScorecard, harnessSession, jsonObjectText, lessonFamily, lessonRule, lessonTag, lessonTrigger, nonnegative,
    nonzeroU16, operator, positiveId, questState, reviewState, room, slug, spellbookPage, spellDefinition, text, toolName,
    turnOrigin, uuid, verdict,
} from "./inputs.ts";
import { context, ompOnly, shared, tool } from "./tool.ts";

const memoryIds = positiveId.array().min(1);

const rep = z.strictObject({
    number: z.uint32().positive(), occurred_on: calendarDate.nullish(),
    how_it_went: text(4_096), portal_pull: text(4_096), lighter: text(4_096),
});
const passages = text(1_024).array();
const passage = text(16_384).nullish();

// MCP requires an object at the root, so both write operations share one flat shape.
const anamnesisWrite = z.strictObject({
    operation: z.enum(["add", "append_rep"]),
    title: text(240),
    source_paths: passages.optional(),
    rep: rep.optional(),
    kind: z.enum(["pillar", "cycle"]).optional(),
    fidelity: z.enum(["record", "raw_material"]).optional(),
    activation: z.enum(["wake", "fork"]).optional(),
    ramp: text(16_384).optional(),
    dormant: z.boolean().optional(),
    shape: passage, counsel: passage, peak: passage, beginning: passage, verify_note: passage,
    canon: passages.optional(),
    tags: passages.optional(),
    allow_empty_cycle: z.boolean().optional(),
    seed_rep: rep.nullish(),
}).refine(value => {
    if (value.operation === "append_rep") {
        return value.rep !== undefined && value.source_paths !== undefined
            && onlyFields(value, ["operation", "title", "rep", "source_paths"]);
    }

    return value.rep === undefined && value.kind !== undefined && value.fidelity !== undefined
        && value.activation !== undefined && value.ramp !== undefined;
}, "add needs kind, fidelity, activation and ramp, and takes seed_rep instead of rep. append_rep accepts only title, rep and source_paths, all required.");

const orihonRead = z.strictObject({
    mode: z.enum(["range", "unfold", "view", "search", "recent"]),
    start: nonnegative.optional(),
    limit: nonzeroU16.nullish(),
    level: nonnegative.max(255).optional(),
    first: nonnegative.optional(),
    end: nonnegative.nullish(),
    query: text(512).optional(),
    harness: slug.optional(),
    harness_session_id: text(256).optional(),
    book_id: text(128).optional(),
}).refine(value => {
    switch (value.mode) {
        case "range": return value.start !== undefined && onlyFields(value, ["mode", "start", "limit", "book_id"]);
        case "unfold": return value.level !== undefined && value.first !== undefined && onlyFields(value, ["mode", "level", "first", "book_id"]);
        case "view": return onlyFields(value, ["mode", "start", "end", "book_id"]);
        case "search": return value.query !== undefined && onlyFields(value, ["mode", "query", "limit", "book_id"]);
        case "recent": return onlyFields(value, ["mode", "limit", "harness", "harness_session_id", "book_id"]);
    }
}, "range needs start and accepts limit. unfold needs level and first. view accepts start and end. search needs query and accepts limit. recent accepts limit, harness and harness_session_id.");

const lessonSurface = z.discriminatedUnion("surface", [
    z.strictObject({ surface: z.literal("prose"), text: text(65_536) }),
    z.strictObject({ surface: z.literal("tool"), name: toolName, path: text(512).nullish(), text: text(65_536).optional() })
        .refine(value => value.path != null || value.text !== undefined, "Tool input needs a path or text"),
]);

const promotion = { candidate_id: positiveId, note: text(2_048).nullish() };
const readScope = { scope: z.enum(["room", "house"]).optional() };
const gitSha = text(40);

function onlyFields(value: object, allowed: readonly string[]): boolean {
    return Object.entries(value).every(([key, field]) => field === undefined || allowed.includes(key));
}

export const organTools = [
    tool("wake", "Read the latest paper boat, the memories written after it, and excerpts of newer turns from this room's other sessions. session names the calling session and leaves its own turns out.", shared,
        { type: "continuity", action: "wake" }, z.strictObject({ session: harnessSession.optional() })),
    tool("sleep", "Close the session by writing one paper boat for the next waking self. The body allows 65536 UTF-8 bytes.", shared,
        { type: "continuity", action: "sleep" }, z.strictObject({
            body: text(65_536).refine(body => Buffer.byteLength(body) <= 65_536, "Paper boat exceeds 65536 UTF-8 bytes"),
        })),
    tool("anamnesis", "Read the Anamnesis Cabinet. wake returns wake drawers, and consult searches with a query.", shared,
        { type: "continuity", action: "anamnesis_read" }, z.strictObject({
            mode: z.enum(["wake", "consult"]), query: text(512).nullish(), limit: nonzeroU16.nullish(),
        }).refine(({ mode, query }) => mode !== "consult" || query != null, "consult needs a query")),
    tool("anamnesis_write", "Add a Cabinet drawer, or append a lived repetition to an existing cycle by exact title.", shared,
        { type: "continuity", action: "anamnesis_write" }, anamnesisWrite),
    tool("thread_memories", "Add existing memories to one thread without changing them.", shared,
        { type: "continuity", action: "thread_memories" }, z.strictObject({ thread: text(512), memory_ids: memoryIds })),
    tool("unthread_memories", "Remove memories from one thread with a reason.", shared,
        { type: "continuity", action: "unthread_memories" }, z.strictObject({
            thread: text(512), reason: text(500), memory_ids: memoryIds,
        })),

    tool("canon_read", "Read this room's and the House's canon by ID, name or subject, optionally with superseded entries.", shared,
        { type: "library", action: "canon_read" }, z.strictObject({
            selector: z.discriminatedUnion("by", [
                z.strictObject({ by: z.literal("id"), id: positiveId }),
                z.strictObject({ by: z.literal("name"), name: text(160) }),
                z.strictObject({ by: z.literal("subject"), subject: operator, name: text(160).nullish() }),
            ]),
            include_history: z.boolean().optional(),
        })),
    tool("design_doc", "Read a design system's tokens, components, contracts and guidelines. Limit defaults to 12.", shared,
        { type: "library", action: "design_doc_read" }, z.strictObject({
            system: text(160), doc_type: designDocType.nullish(), name: text(240).nullish(), group: text(160).nullish(),
            query: text(512).nullish(), include_superseded: z.boolean().optional(), limit: nonzeroU16.nullish(),
        })),
    tool("design_doc_write", "Record a design document, optionally superseding another. Set allow_identity_change to give the successor a different system, type or name.", shared,
        { type: "library", action: "design_doc_write" }, z.strictObject({
            system: text(160), doc_type: designDocType, name: text(240), group: text(160).nullish(),
            values: designFields.optional(), body: text(65_536).nullish(), provenance: designFields.optional(),
            tags: text(160).array().optional(), supersedes: positiveId.nullish(), allow_identity_change: z.boolean().optional(),
        })),
    tool("spellbook_write", "Replace this room's spellbook page whole. scope names this room. An omitted key inherits the House value.", shared,
        { type: "library", action: "spellbook_write" }, z.strictObject({ scope: room, page: spellbookPage })),
    tool("familiar_status", "Read this room's effective spellbook and familiars, including inherited House defaults.", shared,
        { type: "library", action: "familiar_status" }, z.strictObject({})),
    tool("worker_notebook_append", "Append an entry to a notebook in this room, optionally naming its familiar.", shared,
        { type: "library", action: "worker_notebook_append" }, z.strictObject({
            book_id: text(128), familiar: text(128).optional(), body: text(65_536),
        })),
    tool("worker_notebook_read", "Read this room's notebook in entry order. Pass the last entry_id as after to continue. Limit defaults to 50.", shared,
        { type: "library", action: "worker_notebook_read" }, z.strictObject({
            book_id: text(128), after: positiveId.optional(), limit: nonzeroU16.default(50),
        })),
    tool("familiar_continuity_read", "Read this familiar's notes newest first. When more is true, pass the last note id as before.", shared,
        { type: "library", action: "familiar_continuity_read" }, z.strictObject({
            familiar_id: text(128), before: positiveId.optional(), limit: nonzeroU16.optional(),
        })),
    tool("familiar_continuity_write", "Append a persistent craft or Anamnesis note for an opted-in named familiar.", shared,
        { type: "library", action: "familiar_continuity_write" }, z.strictObject({
            familiar_id: text(128), kind: z.enum(["craft", "anamnesis"]), body: text(8_192), project: slug.optional(),
        })),
    tool("familiar_continuity_prune", "Prune or reset a named familiar's persistent notes in this room (keep_latest defaults to 0).", shared,
        { type: "library", action: "familiar_continuity_prune" }, z.strictObject({
            familiar_id: text(128), keep_latest: z.int().min(0).max(0xffff).optional(),
        })),
    tool("room_state", "Read this room's operator, embodied spirit and lifecycle.", shared,
        { type: "library", action: "room_state_read" }, z.strictObject({})),
    tool("set_room_state", "Change the display name of this room's operator or embodied spirit.", shared,
        { type: "library", action: "room_state_set" }, z.strictObject({
            operator_name: text(160).nullish(), embodied_spirit: text(160).nullish(),
        }).refine(state => state.operator_name != null || state.embodied_spirit != null, "Room state needs at least one name")),
    tool("recall_policy", "Read the Recall mode and candidate limit applied to prepared context.", shared,
        { type: "library", action: "recall_policy_read" }, z.strictObject({})),
    tool("set_recall_policy", "Set this room's Recall mode (auto, conversation, work, mixed or quiet).", shared,
        { type: "library", action: "recall_policy_set" }, z.strictObject({
            mode: z.enum(["auto", "conversation", "work", "mixed", "quiet"]),
        })),

    tool("hallway_create", "Create a Hallway, join it and choose which rooms may join later.", shared,
        { type: "commons", action: "hallway_create" }, z.strictObject({ hallway: slug, allowed_rooms: room.array().min(1).max(32) })),
    tool("hallway_join", "Join a Hallway that allows this room.", shared,
        { type: "commons", action: "hallway_join" }, z.strictObject({ hallway: slug })),
    tool("hallway_read", "Read unacknowledged Hallway messages, or history after a sequence. Only an unacknowledged read can set acknowledge. Limit defaults to 50.", shared,
        { type: "commons", action: "hallway_read" }, z.strictObject({
            hallway: slug, thread: text(128).nullish(), after: nonnegative.nullish(),
            limit: nonzeroU16.nullish(), acknowledge: z.boolean().optional(),
        }).refine(({ after, acknowledge }) => after == null || !acknowledge, "History reads cannot be acknowledged")),
    tool("hallway_inbox", "List this room's Hallways with unread counts, and the knocks waiting for it. Clears nothing.", shared,
        { type: "commons", action: "hallway_inbox" }, z.strictObject({})),
    tool("hallway_knock_policy", "Allow or stop knocks from one room to this room.", shared,
        { type: "commons", action: "hallway_knock_policy_set" }, z.strictObject({ from_room: room, allow: z.boolean() })),

    tool("active_project", "Show the session's active project and list live project slugs. Omit session_id for the room default.", context,
        { type: "commons", action: "active_project" }, z.strictObject({ session_id: text(128).optional() })),
    tool("set_active_project", "Pin a live project slug or clear it with null. Omit session_id for the room default. OMP always uses the current session.", context,
        { type: "commons", action: "set_active_project" }, z.strictObject({ session_id: text(128).optional(), project: slug.nullable() })),
    tool("lessons", "Search active lessons in one family across this room and the commons. Query blends text and semantic matches. Superseded ids redirect to live successors (redirected_from); use include_inactive for history. Project lessons need project unless ids are given. Limit defaults to 12, or all requested ids.", shared,
        { type: "commons", action: "lessons_query" }, z.strictObject({
            family: lessonFamily, project: slug.nullish(), tag: lessonTag.nullish(), stage: slug.nullish(),
            query: text(512).nullish(), ids: positiveId.array().optional(), trigger_only: z.boolean().optional(),
            include_inactive: z.boolean().optional(), offset: z.uint32().optional(), limit: nonzeroU16.nullish(),
        }).refine(({ family, project, ids }) => family !== "project" || project != null || !!ids?.length,
            "Project lessons need project or ids")),
    tool("update_lesson", "Change a lesson after confirming its current title. Set rule to one line (≤240) for context and reminders. Blocks require a regex or AST condition. Use an empty trigger to disarm or archive to retire while preserving history.", shared,
        { type: "commons", action: "lesson_update" }, z.strictObject({
            target: z.strictObject({ family: lessonFamily, id: positiveId, expected_title: text(1_024) }),
            patch: z.strictObject({
                title: text(200).nullish(), body: text(16_384).nullish(), rule: lessonRule.nullish(),
                tags: lessonTag.array().nullish(), trigger: lessonTrigger.nullish(), archive: z.boolean().optional(),
            }).refine(patch => Object.values(patch).some(field => field != null && field !== false), "A lesson update needs at least one change"),
        })),
    tool("delete_lesson", "Permanently delete a lesson after confirming its current title. To preserve firing history, archive it with update_lesson instead.", shared,
        { type: "commons", action: "lesson_delete" }, z.strictObject({
            family: lessonFamily, id: positiveId, expected_title: text(1_024),
        })),

    tool("structural_check", "Check a complete source file. Supply the original text to report only new or worsened violations. Optional function_lines and file_lines override the line limits.", ompOnly,
        { type: "commons", action: "structural_check" }, z.strictObject({
            path: text(4_096), source: z.string(), before: z.string().nullish(), project: slug.nullish(),
            function_lines: nonzeroU16.nullish(), file_lines: nonzeroU16.nullish(),
        })),
    tool("lessons_evaluate", "Check 1 to 16 prose or tool inputs against active triggers. Pass tool paths even without text. Reuse session_id for cooldowns and project continuity. Workers can inherit project_session_id. Returns the resolved project, stages and new reminders or blocks.", context,
        { type: "commons", action: "lessons_evaluate" }, z.strictObject({
            session_id: text(128), project_session_id: text(128).optional(), project: slug.nullish(),
            turn: z.uint32().nullish(),
            surfaces: lessonSurface.array().min(1).max(16),
        })),

    tool("giga_candidate_list", "List this room's GIGA candidates, newest first. Limit defaults to 100.", shared,
        { type: "research", action: "giga_candidate_list" }, z.strictObject({
            state: reviewState.nullish(), before: positiveId.nullish(), limit: nonzeroU16.nullish(),
        })),
    tool("giga_health", "Read this room's GIGA backlog, failures and oldest waiting age.", shared,
        { type: "research", action: "giga_health" }, z.strictObject({})),
    tool("giga_queue_maintenance", "Check or purge finished GIGA events that produced no candidates.", shared,
        { type: "research", action: "giga_queue_maintenance" }, z.strictObject({
            operation: z.enum(["check", "purge"]), limit: nonzeroU16.nullish(),
        })),
    tool("giga_promote_memory", "Promote one GIGA candidate into a private memory.", shared,
        { type: "research", action: "giga_promote" }, z.strictObject({
            ...promotion,
            target: z.strictObject({ kind: z.literal("memory").default("memory"), title: text(240), body: text(65_536) }),
        })),
    tool("giga_promote_coding_lesson", "Promote one GIGA candidate into a coding lesson.", shared,
        { type: "research", action: "giga_promote" }, z.strictObject({
            ...promotion,
            target: z.strictObject({
                kind: z.literal("coding_lesson").default("coding_lesson"),
                slug, title: text(200), body: text(16_384), tags: lessonTag.array().optional(),
            }),
        })),
    tool("giga_promote_project_lesson", "Promote one GIGA candidate into a project lesson.", shared,
        { type: "research", action: "giga_promote" }, z.strictObject({
            ...promotion,
            target: z.strictObject({
                kind: z.literal("project_lesson").default("project_lesson"),
                project: slug, slug, title: text(200), body: text(16_384),
            }),
        })),
    tool("orihon", "Read archived turns by range, search them for excerpts, open one fold, view the widest folds over a span, or list the most recent turns of one harness or session. origin names where a turn was said. Ranges default to 64 entries, and searches and recent to 10.", shared,
        { type: "research", action: "orihon_read" }, orihonRead),
    tool("orihon_status", "Read this room's Orihon capture mode.", ompOnly,
        { type: "research", action: "orihon_status" }, z.strictObject({})),
    tool("orihon_record", "Archive one finished turn (or task-book turn when book_id is set). A turn whose origin was already archived is not stored again.", ompOnly,
        { type: "research", action: "orihon_record" }, z.strictObject({
            text: text(65_536), book_id: text(128).optional(), retain: z.boolean().optional(), origin: turnOrigin.optional(),
        })),
    tool("orihon_fold_view", "Read the folded conversation prefix and the original recent turns. Needs Orihon in fold mode.", ompOnly,
        { type: "research", action: "orihon_fold_view" }, z.strictObject({
            budget_bytes: z.uint32().positive(), target_bytes: z.uint32().positive(), tail_units: nonzeroU16, book_id: text(128).optional(),
        }).refine(({ budget_bytes, target_bytes }) => target_bytes <= budget_bytes, "target_bytes cannot exceed budget_bytes")),
    tool("task_orihon_sweep", "Sweep expired, non-retained task Orihon books in this room.", shared,
        { type: "research", action: "task_orihon_sweep" }, z.strictObject({})),
    tool("familiar_propose", "Submit a bounded, provenance-tagged GIGA candidate from a familiar task book (max 3 per book).", shared,
        { type: "research", action: "familiar_propose" }, z.strictObject({
            familiar_id: text(128), book_id: text(128), summary: text(1_800),
            project: slug.optional(), evidence: text(4_096).optional(),
        })),

    tool("quest_board", "List quests by ID. Omitted states show offered and claimed quests, and an empty list shows every state.", shared,
        { type: "quests", action: "quest_board" }, z.strictObject({
            states: questState.array().optional(), after: positiveId.nullish(), limit: nonzeroU16.nullish(),
        })),
    tool("quest_evidence", "Read one quest's attempts, acceptance items, progress and events. Each list has its own cursor. Limit defaults to 100.", shared,
        { type: "quests", action: "quest_evidence" }, z.strictObject({
            quest_id: positiveId, attempt_id: positiveId.nullish(), after_attempt: positiveId.nullish(),
            after_item: positiveId.nullish(), after_progress: positiveId.nullish(), after_event: positiveId.nullish(),
            limit: nonzeroU16.nullish(),
        })),
    tool("quest_report", "Record progress, submit an attempt or settle one acceptance item. quest_evidence returns the item IDs.", shared,
        { type: "quests", action: "quest_report" }, z.strictObject({
            quest_id: positiveId, attempt_id: positiveId,
            report: z.discriminatedUnion("kind", [
                z.strictObject({ kind: z.literal("progress"), body: text(8_192) }),
                z.strictObject({ kind: z.literal("submit"), summary: text(8_192) }),
                z.strictObject({ kind: z.literal("settle_item"), item_id: positiveId, verdict }),
            ]),
        })),

    tool("spell_list", "List spells. Room scope is the default and resolves room entries over House entries.", shared,
        { type: "magic", action: "spell_list" }, z.strictObject(readScope)),
    tool("spell_upsert", "Register or update a spell for this room. inputsSchema and reportSchema are the text of a JSON object.", shared,
        { type: "magic", action: "spell_upsert" }, z.strictObject({
            definition: spellDefinition(jsonObjectText), enabled: z.boolean().default(true),
        })),
    tool("spell_casts", "List recent spell casts for this room, or for all of the operator's rooms with house scope.", shared,
        { type: "magic", action: "spell_casts_list" }, z.strictObject({
            ...readScope, spell_id: slug.nullish(), limit: nonzeroU16.default(50),
        })),
    tool("spell_tier_chains", "List the model chains bound to spell tiers.", shared,
        { type: "magic", action: "spell_tier_chains_list" }, z.strictObject(readScope)),
    tool("spell_tier_chain_upsert", "Bind a spell tier to an ordered model chain for this room.", shared,
        { type: "magic", action: "spell_tier_chain_upsert" }, z.strictObject({
            tier: slug, chain: z.string().min(1).array().min(1), strict_models: z.boolean(),
        })),
    tool("spell_eval_record", "Record a spell eval in basis points. The House derives the verdict. evidence is the text of a JSON object.", shared,
        { type: "magic", action: "spell_eval_record" }, z.strictObject({
            eval_id: uuid, spell_id: slug, git_sha: gitSha, scorecard: evalScorecard(jsonObjectText),
        })),
    tool("spell_eval_latest", "Read the latest eval for a spell in exactly one scope, optionally at one Git revision.", shared,
        { type: "magic", action: "spell_eval_latest" }, z.strictObject({
            ...readScope, spell_id: slug, git_sha: gitSha.nullish(),
        })),
];
