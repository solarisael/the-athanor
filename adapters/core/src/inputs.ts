import { z } from "zod/v4";

const kebab = z.string().regex(/^[a-z][a-z0-9]*(?:-[a-z0-9]+)*$/);
export const slug = kebab.max(128);
export const specialty = z.union([slug, z.literal("3d")]);
export const workStage = z.enum(["start", "plan", "build", "prove", "ship"]);
export const room = kebab.max(64).refine(key => key !== "house" && key !== "all", "Reserved room key");
export const commonsOrRoom = z.union([z.literal("house"), room]);
export const operator = z.string().max(64).regex(/^[a-z][a-z0-9]*(?:[-_][a-z0-9]+)*$/);
export const uuid = z.string().regex(/^[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}$/);
export const sha256 = z.string().regex(/^[a-f0-9]{64}$/);
export const positiveId = z.int().positive();
export const nonnegative = z.int().nonnegative();
export const nonzeroU16 = z.int().min(1).max(65_535);
export const calendarDate = z.iso.date().refine(date => !date.startsWith("0000"));
export const topic = z.enum(["recall", "receipts", "chat"]);
export const orihonMode = z.enum(["off", "log", "fold"]);
export const castPhase = z.enum(["running", "retrying", "delivered", "degraded", "refused"]);
export const castHonesty = z.enum(["primary", "disclosed_fallback", "unverifiable", "silent_fallback"]);
export const verdict = z.enum(["met", "rejected", "not_applicable"]);
export const reviewState = z.enum(["pending", "curio", "promoted", "dismissed"]);
export const questState = z.enum(["draft", "offered", "claimed", "submitted", "refused", "settled", "abandoned"]);
export const lessonFamily = z.enum(["coding", "project", "writing", "design", "audio"]);
export const lessonTag = z.union([slug, z.enum([
    "familiar-role:shared", "familiar-role:scout", "familiar-role:executor",
    "familiar-role:tester", "familiar-role:verifier", "familiar-role:builder",
])]);
export const urgency = z.enum(["block", "remind"]);
export const designDocType = z.enum(["token", "component", "contract", "guideline"]);

// Rust trims Unicode White_Space (including U+0085, excluding U+FEFF), not JS whitespace.
function trimText(value: string): string {
    let start = 0;
    let end = value.length;

    while (start < end && /\p{White_Space}/u.test(value[start])) start++;
    while (end > start && /\p{White_Space}/u.test(value[end - 1])) end--;

    return value.slice(start, end);
}

function withinScalars(value: string, max: number): boolean {
    if (value.length <= max) return true;
    if (value.length > 2 * max) return false;

    let count = 0;
    for (const _ of value) {
        if (++count > max) return false;
    }

    return true;
}

export function text(max: number) {
    return z.string().overwrite(trimText)
        .refine(value => /[^\p{White_Space}\u200b-\u200d\ufeff]/u.test(value), "Text is empty")
        .refine(value => !/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f\p{Cs}]/u.test(value), "Invalid text character")
        .refine(value => withinScalars(value, max), `Text exceeds ${max} Unicode characters`)
        .meta({ minLength: 1, maxLength: max });
}

export const timestamp = z.iso.datetime({ offset: true });
/** One conversation in one harness. Two panes in the same room are two sessions. */
export const harnessSession = z.strictObject({ harness: slug, harness_session_id: text(256) });
/** The Host stores one page for each harness and `source_turn_id` in a room, however often it arrives. */
export const turnOrigin = harnessSession.extend({
    source_turn_id: text(256).optional(), model: text(160).optional(), said_at: timestamp.optional(),
});

export const lessonRule = text(240).regex(/^[^\r\n\u2028\u2029]*$/, "A lesson rule must fit on one line");

export const visibilityScope = z.discriminatedUnion("scope", [
    z.strictObject({ scope: z.literal("private") }),
    z.strictObject({ scope: z.literal("company") }),
    z.strictObject({ scope: z.literal("up"), min_elevation: z.int().min(0).max(32_767) }),
]);

// MCP requires an object at the root. The wire flattens both kind and family into it.
const rememberFields = z.strictObject({
    kind: z.enum(["memory", "lesson"]),
    room: z.literal("house").optional(),
    title: text(240),
    body: text(65_536),
    scope: visibilityScope.optional(),
    event_date: calendarDate.nullish(),
    supersedes: positiveId.nullish(),
    rule: lessonRule.nullish(),
    family: lessonFamily.optional(),
    slug: slug.optional(),
    tags: lessonTag.array().optional(),
    project: slug.optional(),
    stage: slug.optional(),
});

type Fields = z.output<typeof rememberFields>;
type Remember = Pick<Fields, "room" | "title" | "body" | "supersedes"> & (
    | ({ kind: "memory"; scope: z.output<typeof visibilityScope> } & Pick<Fields, "event_date">)
    | ({ kind: "lesson"; slug: string } & Pick<Fields, "rule" | "tags"> & (
        | { family: "coding" | "writing" | "design" }
        | { family: "project"; project: string }
        | { family: "audio"; stage: string }
    ))
);

function rejectField(ctx: z.RefinementCtx, field: string, message: string) {
    ctx.addIssue({ code: "custom", path: [field], message });
}

function validateMemory(value: Fields, ctx: z.RefinementCtx) {
    if (value.scope === undefined) rejectField(ctx, "scope", "Memory requires scope");

    for (const field of ["rule", "family", "slug", "tags", "project", "stage"] as const) {
        if (value[field] !== undefined) rejectField(ctx, field, `Memory cannot set ${field}`);
    }
}

function validateLesson(value: Fields, ctx: z.RefinementCtx) {
    for (const field of ["scope", "event_date"] as const) {
        if (value[field] !== undefined) rejectField(ctx, field, `Lesson cannot set ${field}`);
    }

    const checks: [boolean, string, string][] = [
        [!value.family, "family", "Lesson requires family"],
        [!value.slug, "slug", "Lesson requires slug"],
        [!withinScalars(value.title, 200), "title", "Lesson title must be ≤200 characters"],
        [!withinScalars(value.body, 16_384), "body", "Lesson body must be ≤16384 characters"],
    ];

    for (const [bad, field, message] of checks) {
        if (bad) rejectField(ctx, field, message);
    }

    const needsProject = value.family === "project";

    if (needsProject !== (value.project !== undefined)) {
        rejectField(ctx, "project", needsProject ? "Project lesson requires project" : "Only project lessons accept project");
    }

    const needsStage = value.family === "audio";

    if (needsStage !== (value.stage !== undefined)) {
        rejectField(ctx, "stage", needsStage ? "Audio lesson requires stage" : "Only audio lessons accept stage");
    }
}

export const remember: z.ZodType<Remember> = rememberFields.superRefine((value, ctx) => {
    if (value.kind === "memory") return validateMemory(value, ctx);

    validateLesson(value, ctx);
}) as unknown as z.ZodType<Remember>;

export const cast = z.strictObject({
    cast_id: uuid,
    spell_id: slug,
    honesty: castHonesty,
    phase: castPhase.exclude(["running", "retrying"]),
    bounces: z.int32().nonnegative(),
    target_digest: sha256,
}).refine(({ phase, honesty }) => {
    if (phase === "delivered") return honesty === "primary";
    if (phase === "degraded") return honesty !== "silent_fallback";

    return true;
}, "Delivered casts require the primary model; degraded casts forbid silent fallback");

export const evidence = z.strictObject({
    manifest_targets: z.uint32(),
    covered: z.uint32(),
    not_covered: z.uint32(),
    findings: z.uint32(),
    bad_quotes: z.uint32(),
    verifier: z.discriminatedUnion("status", [
        z.strictObject({ status: z.literal("not_run") }),
        z.strictObject({ status: z.literal("failed") }),
        z.strictObject({ status: z.literal("passed"), findings_sampled: z.uint32(), clean_sampled: z.uint32() }),
    ]),
});

type Json = z.output<z.ZodJSONSchema>;

const jsonLimits = "Expected a JSON object within 8 levels, 256 values, 64 entries per container, 128-byte keys and 4096-byte strings";

function boundedString(value: string, maxBytes: number): string {
    if (value.length > maxBytes || Buffer.byteLength(value) > maxBytes || /\p{Cs}/u.test(value)) throw new Error(jsonLimits);

    return value;
}

// The Host enforces the same limits. The depth check also ends cycles, and shared nodes count each time they appear.
// Copying keeps the caller's later changes out of the issued command.
function copyJson(value: unknown, budget: { nodes: number }, depth = 0): Json {
    if (depth > 8 || --budget.nodes < 0) throw new Error(jsonLimits);
    if (value === null || typeof value === "boolean" || (typeof value === "number" && Number.isFinite(value))) return value;
    if (typeof value === "string") return boundedString(value, 4_096);
    if (typeof value !== "object") throw new Error(jsonLimits);

    const prototype: unknown = Object.getPrototypeOf(value);

    if (Array.isArray(value)) {
        // One own key per item plus length: no holes and no named properties.
        if (prototype !== Array.prototype || value.length > 64 || Reflect.ownKeys(value).length !== value.length + 1) {
            throw new Error(jsonLimits);
        }

        const items: Json[] = [];
        for (let index = 0; index < value.length; index++) {
            const item = Object.getOwnPropertyDescriptor(value, index);
            if (!item?.enumerable || !("value" in item)) throw new Error(jsonLimits);
            items.push(copyJson(item.value, budget, depth + 1));
        }
        return items;
    }

    const keys = Reflect.ownKeys(value);

    if ((prototype !== Object.prototype && prototype !== null) || keys.length > 64) throw new Error(jsonLimits);

    // fromEntries keeps a "__proto__" key as data.
    return Object.fromEntries(keys.map(key => {
        const property = Object.getOwnPropertyDescriptor(value, key);

        if (typeof key !== "string" || key === "" || !property?.enumerable || !("value" in property)) throw new Error(jsonLimits);

        return [boundedString(key, 128), copyJson(property.value, budget, depth + 1)];
    }));
}

function copyJsonObject(value: unknown): Record<string, Json> {
    const copy = copyJson(value, { nodes: 256 });

    if (typeof copy !== "object" || copy === null || Array.isArray(copy)) throw new Error(jsonLimits);

    return copy;
}

// A recursive schema such as z.json() would put $ref in tool schemas.
export const designFields = z.unknown().transform((input, ctx) => {
    try {
        return copyJsonObject(input);
    } catch {
        ctx.issues.push({ code: "custom", input, message: jsonLimits });
        return z.NEVER;
    }
}).meta({ type: "object", maxProperties: 64, propertyNames: { minLength: 1, maxLength: 128 }, additionalProperties: {} });

export const jsonObjectText = text(65_536).refine(value => {
    try {
        copyJsonObject(JSON.parse(value));
        return true;
    } catch {
        return false;
    }
}, jsonLimits);

// Unlike slugs, tool names may contain underscores.
export const toolName = z.string().regex(/^[a-z][a-z0-9_-]{0,63}$/);

// The Host compiles the glob and refuses invalid syntax.
const triggerScope = z.union([
    z.enum(["text", "tool"]),
    z.strictObject({ named_tool: toolName }),
    z.strictObject({ named_tool_path: z.strictObject({ tool: toolName, glob: text(256) }) }),
]);

export const lessonTrigger = z.strictObject({
    condition: z.string().array().optional(),
    ast_condition: z.string().array().optional(),
    trigger_scope: triggerScope.array().optional(),
    language_keys: slug.array().optional(),
    urgency: urgency.optional(),
    repeat_cooldown_turns: z.uint32().positive().nullish(),
    repeat_cooldown_secs: z.uint32().positive().nullish(),
});

// Omitted keys inherit the House page. The Host refuses null.
export const spellbookPage = z.strictObject({
    version: nonnegative.max(255).optional(),
    collective: z.string().optional(),
    collectiveAliases: z.string().array().optional(),
    spellbookAliases: z.string().array().optional(),
    guide: z.string().optional(),
    familiars: z.strictObject({
        id: slug,
        name: text(160),
        aliases: text(160).array().optional(),
        lane: z.enum(["smol-scout", "smol-executor", "tester", "verifier"]),
        ompAgent: slug.optional(),
        modelRole: text(160).optional(),
        description: text(8_192),
        temperament: z.string().optional(),
        appearance: z.string().optional(),
    persistent: z.boolean().optional(),
    pinnedBook: text(128).optional(),
    }).array().optional(),
});

/** Schemas cross the wire as JSON text, bounded only on the way in. */
export function spellDefinition<S extends z.ZodType<string>>(json: S) {
    return z.strictObject({
        id: slug,
        version: text(128),
        class: z.enum(["map-reduce", "stateful-workflow"]),
        purpose: text(4_096),
        gitSha: z.string().nullish(),
        inputsSchema: json.nullish(),
        roles: z.record(slug, z.strictObject({
            tier: slug,
            tools: text(128).array(),
            promptFile: text(1_024),
            unit: text(128).nullish(),
            maxFindingsPerTarget: z.uint32().nullish(),
            description: text(4_096).nullish(),
        })),
        reportSchema: json.nullish(),
        proofCheckers: z.enum(["file-quote", "command-repro", "browser-walk", "repo-diff"]).array(),
        evalSuite: text(1_024).nullish(),
        aliases: slug.array().optional(),
        bounceCap: z.uint32(),
    });
}

export function evalScorecard<S extends z.ZodType<string>>(json: S) {
    return z.strictObject({
        fidelityOk: z.boolean(),
        coverageOk: z.boolean(),
        fallbackOk: z.boolean(),
        trials: z.uint32(),
        minTrials: z.uint32(),
        recallBps: z.uint32(),
        baseRecallBps: z.uint32(),
        fpBps: z.uint32(),
        baseFpBps: z.uint32(),
        evidence: json,
    });
}
