import { z } from "zod/v4";
import {
    cast, evidence, orihonMode, positiveId, remember, room, sha256, slug, text, topic, uuid, visibilityScope,
} from "./inputs.ts";

const shared = { omp: true, mcp: true, antigravity: false };
const context = { ...shared, antigravity: true };
const lifecycle = { ...shared, mcp: false };
const nonzeroU16 = z.int().min(1).max(65_535);
const verdict = z.enum(["met", "rejected", "not_applicable"]);
const settlement = { quest_id: positiveId, item_id: positiveId, verdict };

const definitions = [
    tool("recall", "Search the House memories visible in this room.", context,
        { type: "recall_query" }, z.strictObject({ query: text(512), limit: nonzeroU16.nullish() })),
    tool("remember", "Save a memory with scope, or a lesson with family and slug. Project lessons need project, audio needs stage, and only coding accepts tags. Lesson titles and bodies allow 200 and 16384 characters.", shared,
        { type: "remember_write" }, remember),
    tool("amend_memory", "Append a correction to an existing memory.", shared,
        { type: "amend_memory" }, z.strictObject({ target_id: positiveId, changed: text(4_096) })),
    tool("canon_write", "Record a canon entity for the House or a room with explicit visibility.", shared,
        { type: "canon_write" }, z.strictObject({
            owner: z.union([z.literal("house"), room]), name: text(160), entity_type: slug,
            summary: text(16_384), scope: visibilityScope, supersedes: positiveId.nullish(),
        })),

    tool("hallway_post", "Post a Hallway message, optionally in a thread.", shared,
        { type: "hallway_post" }, z.strictObject({ hallway: slug, body: text(16_384), thread: slug.nullish() })),
    tool("hallway_knock_create", "Request a turn in another room before the knock expires.", shared,
        { type: "hallway_knock_create" }, z.strictObject({ target_room: room, prompt: text(8_192), ttl_secs: z.uint32().positive() })),
    tool("hallway_knock_step", "Claim, settle or expire a Hallway knock.", shared,
        { type: "hallway_knock_step" }, z.strictObject({
            knock_id: uuid, event: z.enum(["claim", "settle_started", "settle_completed", "settle_failed", "expire"]),
        })),

    tool("docket_post_quest", "Post a quest under an existing Docket goal.", shared,
        { type: "docket", action: "post_quest" }, z.strictObject({ goal_id: positiveId, slug, title: text(240) })),
    tool("docket_claim", "Claim a Docket quest for this room.", shared,
        { type: "docket", action: "claim" }, z.strictObject({ quest_id: positiveId })),
    tool("docket_submit", "Submit a summary for a specific quest attempt.", shared,
        { type: "docket", action: "submit" }, z.strictObject({ quest_id: positiveId, attempt_id: positiveId, summary: text(8_192) })),
    tool("docket_settle_item", "Settle an acceptance item against the reviewed attempt.", shared,
        { type: "docket_settle_item" }, z.strictObject({ ...settlement, attempt_id: positiveId })),
    tool("docket_abandon", "Abandon a Docket quest with a reason.", shared,
        { type: "docket", action: "abandon" }, z.strictObject({ quest_id: positiveId, reason: text(512) })),

    tool("restart_request", "Request a restart with a capability digest.", lifecycle,
        { type: "restart", action: "request" }, z.strictObject({ reason: text(512), capability_digest: sha256 })),
    tool("restart_transition", "Advance a restart intent with its proof digest.", lifecycle,
        { type: "restart", action: "transition" }, z.strictObject({
            intent_id: uuid, proof_digest: sha256,
            event: z.enum(["arm_exit", "keeper_claim", "begin_relaunch", "verify_successor", "fail", "expire"]),
        })),
    tool("giga_review", "Review a GIGA candidate and optionally record a note.", shared,
        { type: "giga_review" }, z.strictObject({
            candidate_id: positiveId, event: z.enum(["promote", "park_curio", "dismiss", "revisit"]), note: text(2_048).nullish(),
        })),
    tool("chat_say", "Send a chat turn with its own stable turn ID.", shared,
        { type: "chat_say" }, z.strictObject({ turn_id: uuid, text: text(32_768) })),
    tool("orihon_mode", "Set Orihon conversation capture to off, log or fold.", shared,
        { type: "orihon_mode_set" }, z.strictObject({ mode: orihonMode })),
    tool("spell_cast_evidence", "Record a terminal spell cast with coverage and verifier observations.", shared,
        { type: "spell_cast_evidence" }, z.strictObject({ cast, evidence })),
    tool("worker_step", "Advance the named worker instance through its lifecycle.", lifecycle,
        { type: "worker_step" }, z.strictObject({
            instance_id: uuid, event: z.enum(["bind_session", "begin_work", "request_handoff", "settle", "budget_exhausted", "retire"]),
        })),
    tool("spirit_step", "Retire or reopen the spirit of a specific room.", lifecycle,
        { type: "spirit_step" }, z.strictObject({ target_room: room, event: z.enum(["retire", "reopen"]) })),
    tool("prepare_context", "Ask the Host for context within a byte budget.", context,
        { type: "prepare_context" }, z.strictObject({ query: text(512), max_bytes: nonzeroU16 })),
];

// Transport commands and evidence-free forms recognized by the protocol aren't tools.
const wireOnly = z.discriminatedUnion("type", [
    z.strictObject({ type: z.literal("subscribe"), topic }),
    z.strictObject({ type: z.literal("unsubscribe"), topic }),
    cast.safeExtend({ type: z.literal("spell_cast_record") }),
    z.strictObject({ type: z.literal("docket"), action: z.literal("settle_item"), ...settlement }),
]);

export type ClientCommand = ReturnType<(typeof definitions)[number]["command"]> | z.output<typeof wireOnly>;
export type Tool = {
    name: string;
    description: string;
    surfaces: typeof shared;
    schema: z.ZodObject;
    /** Pass the output of this tool's schema, not raw arguments. */
    command(parsed: unknown): ClientCommand;
};
export const catalog: readonly Tool[] = definitions;

export function parseTool(name: string, raw: unknown): ClientCommand {
    const entry = catalog.find(tool => tool.name === name);

    if (!entry) throw new Error("Unknown House tool");

    return entry.command(entry.schema.parse(raw));
}

// Only immutable commands issued here can skip a second parse at the client edge.
const issued = new WeakSet<object>();

function freezeTree(value: unknown): void {
    if (typeof value !== "object" || value === null) return;

    for (const child of Object.values(value)) freezeTree(child);
    Object.freeze(value);
}

function tool<const T extends { type: string; action?: string }, S extends z.ZodObject>(
    name: string, description: string, surfaces: typeof shared, tags: T, input: S,
) {
    const commands = new WeakMap<object, T & z.output<S>>();
    const schema = input.check(({ value, issues }) => {
        if (issues.length) return;

        const command = { ...tags, ...value };
        freezeTree(command);
        issued.add(command);
        commands.set(value, command);
    });

    function command(parsed: unknown) {
        const result = typeof parsed === "object" && parsed !== null && commands.get(parsed);

        if (!result) throw new Error(`Expected validated ${name} arguments`);

        return result;
    }

    return { name, description, surfaces, tags, schema, command };
}

export const clientCommand = z.transform((raw: unknown, ctx): ClientCommand => {
    if (typeof raw === "object" && raw !== null && !Array.isArray(raw) && "type" in raw) {
        if (issued.has(raw)) return raw as ClientCommand;

        const { type, ...fields } = raw;
        const entry = definitions.find(({ tags }) => tags.type === type
            && ("action" in fields ? "action" in tags && tags.action === fields.action : !("action" in tags)));

        if (entry) {
            if ("action" in fields) delete fields.action;

            const parsed = entry.schema.safeParse(fields);

            if (parsed.success) return entry.command(parsed.data);

            ctx.issues.push({ code: "custom", input: raw, message: "Invalid House command fields" });
            return z.NEVER;
        }
    }

    const result = wireOnly.safeParse(raw);

    if (result.success) return result.data;

    ctx.issues.push({ code: "custom", input: raw, message: "Invalid House command" });
    return z.NEVER;
});
