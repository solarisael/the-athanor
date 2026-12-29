import { z } from "zod/v4";
import {
  castHonesty, castPhase, calendarDate, commonsOrRoom, designDocType, evalScorecard, evidence, lessonFamily, lessonTag, lessonTrigger,
  operator, orihonMode, positiveId, questState, reviewState, room, sha256, slug, spellbookPage, spellDefinition, timestamp, turnOrigin, urgency, workStage,
  uuid, verdict,
} from "./inputs.ts";

const integer = z.int();
const count = integer.nonnegative();

const anamnesisEntry = z.strictObject({
  id: positiveId,
  owner: commonsOrRoom,
  kind: z.enum(["pillar", "cycle"]),
  fidelity: z.enum(["record", "raw_material"]),
  activation: z.enum(["wake", "fork"]),
  active: z.boolean(),
  title: z.string(),
  ramp: z.string(),
  shape: z.string().nullable(),
  counsel: z.string().nullable(),
  peak: z.string().nullable(),
  beginning: z.string().nullable(),
  verify_note: z.string().nullable(),
  canon: z.string().array(),
  source_paths: z.string().array(),
  tags: z.string().array(),
  reps: z.strictObject({
    number: z.uint32().positive(),
    occurred_on: calendarDate.nullable(),
    how_it_went: z.string(),
    portal_pull: z.string(),
    lighter: z.string(),
    source_path: z.string().nullable(),
  }).array(),
});

const boat = z.strictObject({
  id: positiveId, room, title: z.string(), body: z.string(), event_date: calendarDate.nullable(),
  created_at: timestamp, source_path: z.string(), operator: operator.nullable(),
});

const canonEntity = z.strictObject({
  id: integer, owner: z.string(), subject: z.string().nullable(), name: z.string(), entity_type: z.string(),
  summary: z.string(), authority: z.enum(["active", "superseded", "archived"]), superseded_by: integer.nullable(),
});

const designDoc = z.strictObject({
  id: integer, room: z.string(), system: z.string(), doc_type: designDocType, name: z.string(),
  group: z.string().nullable(), values: z.json(), body: z.string(), provenance: z.json(),
  tags: z.string().array(), authority: canonEntity.shape.authority, superseded_by: integer.nullable(), created_at: timestamp,
});

const roomState = z.strictObject({
  room, operator: operator.nullable(), operator_name: z.string().nullable(),
  embodied_spirit: z.string().nullable(), lifecycle: z.enum(["active", "retired"]),
});

const lesson = z.strictObject({
  id: positiveId, scope: commonsOrRoom, project: z.string().nullable(), slug: z.string(), title: z.string(),
  body: z.string(), rule: z.string().nullable(), tags: lessonTag.array(), stage: slug.nullable(), trigger: lessonTrigger.nullable(),
  authority_state: canonEntity.shape.authority, superseded_by: positiveId.nullable(),
  redirected_from: positiveId.array().optional(),
});

const orihonSpan = { level: count.max(255), first: count, last: count };
const orihonEntry = z.discriminatedUnion("kind", [
  z.strictObject({
    kind: z.literal("unit"), seq: count, text: z.string(), origin: turnOrigin.optional(), recorded_at: timestamp.optional(),
  }),
  z.strictObject({ kind: z.literal("fold"), ...orihonSpan, text: z.string() }),
]);

const attemptState = z.enum(["active", "yielded", "reclaimed", "settled"]);
const quest = z.strictObject({
  quest_id: integer, goal_id: integer, title: z.string(), slug: z.string(), room: room.nullable(), state: questState,
  claim_epoch: integer, acceptance_digest: sha256.nullable(), predecessor_id: integer.nullable(),
  attempt: z.strictObject({ attempt_id: integer, room, state: attemptState }).nullable(),
  acceptance: z.strictObject({ met: count, rejected: count, not_applicable: count, pending: count }),
});

const spell = z.strictObject({
  scope: commonsOrRoom, enabled: z.boolean(), definition: spellDefinition(z.string()), updated_at: timestamp,
});
const tierChain = z.strictObject({
  scope: commonsOrRoom, tier: slug, chain: z.string().array(), strict_models: z.boolean(), updated_at: timestamp,
});
const spellCast = z.strictObject({
  cast_id: uuid, room, spell_id: slug, honesty: castHonesty, phase: castPhase, bounces: z.int32(), target_digest: sha256,
  policy: z.strictObject({
    registry_scope: commonsOrRoom, spell_version: z.string(), git_sha: z.string().nullable(),
    max_bounces: integer, strict_models: z.boolean(),
  }),
  evidence,
  decision: z.discriminatedUnion("outcome", [
    z.strictObject({ outcome: z.enum(["delivered", "degraded"]) }),
    z.strictObject({ outcome: z.literal("retry"), reason: z.enum(["coverage", "quotes", "verify"]) }),
    z.strictObject({
      outcome: z.literal("refused"), reason: z.enum(["silent_fallback", "unverifiable", "empty_manifest", "bounce_limit"]),
    }),
  ]),
  created_at: timestamp,
});
const spellEval = z.strictObject({
  eval_id: uuid, registry_scope: commonsOrRoom, spell_id: slug, git_sha: z.string(),
  verdict: z.enum(["allow", "retry_eval", "escalate", "block"]), scorecard: evalScorecard(z.string()), created_at: timestamp,
});

function continuity<Tag extends z.ZodRawShape>(tag: Tag) {
  const type = z.literal("continuity");

  return z.discriminatedUnion("action", [
    z.strictObject({
      ...tag, type, action: z.literal("anamnesis_read"), entries: anamnesisEntry.array(), unverifiable: positiveId.array(),
      omitted_drawers: count.default(0), omitted_unverifiable: count.default(0),
    }),
    z.strictObject({
      ...tag, type, action: z.literal("anamnesis_write"), drawer_id: positiveId, title: z.string(),
      rep_number: z.uint32().positive().nullable(),
    }),
    z.strictObject({
      ...tag, type, action: z.literal("thread_memories"), thread: z.string(),
      memories: z.strictObject({
        id: positiveId, title: z.string(), already_member: z.boolean(), linked_after: positiveId.nullable(),
      }).array(),
    }),
    z.strictObject({
      ...tag, type, action: z.literal("unthread_memories"), thread: z.string(), reason: z.string(),
      memories: z.strictObject({
        id: positiveId, title: z.string(), was_member: z.boolean(),
        relinked_to: positiveId.nullable(), relinked_successors: positiveId.array(),
      }).array(),
    }),
    z.strictObject({
      ...tag, type, action: z.literal("wake"), boat: boat.nullable(),
      unboated: z.strictObject({
        id: positiveId, title: z.string(), event_date: calendarDate.nullable(), created_at: timestamp,
      }).array(),
      unboated_truncated: z.boolean(), recent: orihonEntry.array().default([]),
    }),
    z.strictObject({ ...tag, type, action: z.literal("sleep"), memory_id: positiveId, outbox_id: positiveId, source_path: z.string() }),
  ]);
}

function library<Tag extends z.ZodRawShape>(tag: Tag) {
  const type = z.literal("library");

  return z.discriminatedUnion("action", [
    z.strictObject({ ...tag, type, action: z.literal("canon_read"), entities: canonEntity.array() }),
    z.strictObject({
      ...tag, type, action: z.literal("design_doc_read"), documents: designDoc.array(),
      taxonomy: z.strictObject({ doc_type: designDocType, count }).array(),
    }),
    z.strictObject({ ...tag, type, action: z.literal("design_doc_write"), id: integer }),
    z.strictObject({ ...tag, type, action: z.literal("spellbook_write"), scope: commonsOrRoom, effective: spellbookPage }),
    z.strictObject({ ...tag, type, action: z.literal("familiar_status"), effective: spellbookPage }),
    z.strictObject({ ...tag, type, action: z.literal("worker_notebook_append"), entry_id: positiveId }),
    z.strictObject({
      ...tag, type, action: z.literal("worker_notebook_read"), more: z.boolean(),
      entries: z.strictObject({
        entry_id: positiveId, familiar: z.string().nullable(), body: z.string(), created_at: timestamp,
      }).array(),
    }),
    z.strictObject({ ...tag, type, action: z.enum(["room_state_read", "room_state_set"]), state: roomState }),
    z.strictObject({
      ...tag, type, action: z.enum(["recall_policy_read", "recall_policy_set"]),
      policy: z.strictObject({
        requested_mode: z.enum(["auto", "conversation", "work", "mixed", "quiet"]), max_candidates: count.max(0xffff),
      }),
    }),
    z.strictObject({
      ...tag, type, action: z.literal("familiar_continuity_read"), persistent: z.boolean(), more: z.boolean(),
      notes: z.strictObject({
        id: positiveId, kind: z.enum(["craft", "anamnesis"]), body: z.string(),
        project: slug.optional(), created_at: timestamp,
      }).array(),
    }),
    z.strictObject({ ...tag, type, action: z.literal("familiar_continuity_write"), id: positiveId }),
    z.strictObject({ ...tag, type, action: z.literal("familiar_continuity_prune"), deleted: count }),
  ]);
}

function commons<Tag extends z.ZodRawShape>(tag: Tag) {
  const type = z.literal("commons");

  return z.discriminatedUnion("action", [
    z.strictObject({ ...tag, type, action: z.enum(["hallway_create", "hallway_join"]), hallway: slug }),
    z.strictObject({
      ...tag, type, action: z.literal("hallway_read"), more: z.boolean(),
      messages: z.strictObject({ sequence: integer, from_room: room, thread: z.string().nullable(), body: z.string() }).array(),
    }),
    z.strictObject({
      ...tag, type, action: z.literal("hallway_inbox"),
      hallways: z.strictObject({
        hallway: slug, joined: z.boolean(), unread: count, latest_sequence: integer.nullable(),
      }).array(),
      knocks: z.strictObject({ knock_id: uuid, from_room: room, expires_at: timestamp }).array(),
    }),
    z.strictObject({ ...tag, type, action: z.literal("hallway_knock_policy_set"), from_room: room, allow: z.boolean() }),
    z.strictObject({ ...tag, type, action: z.literal("active_project"), active_project: slug.nullable(), projects: slug.array() }),
    z.strictObject({ ...tag, type, action: z.literal("lessons_query"), lessons: lesson.array(), more: z.boolean() }),
    z.strictObject({ ...tag, type, action: z.literal("lesson_update"), lesson }),
    z.strictObject({ ...tag, type, action: z.literal("lesson_delete"), id: positiveId }),
    z.strictObject({ ...tag, type, action: z.literal("structural_check"), retry: z.boolean(), message: z.string() }),
    z.strictObject({
      ...tag, type, action: z.literal("lessons_evaluate"), ast_unavailable: z.uint32(),
      active_project: slug.nullable(), project_choices: slug.array().optional(), stages: workStage.array(),
      fired: z.strictObject({
        lesson_id: positiveId, family: lessonFamily, title: z.string(), body: z.string(), urgency,
        pattern_kind: z.enum(["regex", "ast", "surface"]), matched_pattern: z.string(), fires: integer.positive(),
      }).array(),
    }),
  ]);
}

function research<Tag extends z.ZodRawShape>(tag: Tag) {
  const type = z.literal("research");

  return z.discriminatedUnion("action", [
    z.strictObject({
      ...tag, type, action: z.literal("giga_candidate_list"),
      candidates: z.strictObject({
        candidate_id: integer, event_id: integer.nullable(), summary: z.string(), proof_ids: z.string().array(), state: reviewState,
      }).array(),
    }),
    z.strictObject({
      ...tag, type, action: z.literal("giga_health"),
      backlog: count, dead_letter: count, failure_streak: count, oldest_age_secs: integer.nullable(),
    }),
    z.strictObject({ ...tag, type, action: z.literal("giga_queue_maintenance"), eligible: integer.array(), deleted: count }),
    z.strictObject({
      ...tag, type, action: z.literal("giga_promote"), candidate_id: positiveId,
      record: z.strictObject({ kind: z.enum(["memory", "lesson"]), id: positiveId }),
    }),
    z.strictObject({
      ...tag, type, action: z.literal("orihon_read"), end: count, next: count.nullable(),
      entries: orihonEntry.array(),
    }),
    z.strictObject({ ...tag, type, action: z.literal("orihon_status"), mode: orihonMode, since: timestamp.optional() }),
    z.strictObject({
      ...tag, type, action: z.literal("orihon_record"), seq: count, digest: sha256, folded_nodes: z.uint32(),
      replayed: z.literal(true).optional(),
    }),
    z.strictObject({
      ...tag, type, action: z.literal("orihon_fold_view"), view_mode: z.enum(["growing", "compacting"]),
      end: count, cut: count, prefix: z.string(), tail: orihonEntry.array(),
      folded_spans: z.strictObject(orihonSpan).array(), transitions: z.uint32(),
    }),
    z.strictObject({ ...tag, type, action: z.literal("task_orihon_sweep"), swept: count }),
    z.strictObject({
      ...tag, type, action: z.literal("familiar_propose"),
      candidate_id: positiveId, remaining_for_book: count.max(255),
    }),
  ]);
}

function quests<Tag extends z.ZodRawShape>(tag: Tag) {
  const type = z.literal("quests");

  return z.discriminatedUnion("action", [
    z.strictObject({ ...tag, type, action: z.literal("quest_board"), quests: quest.array() }),
    z.strictObject({
      ...tag, type, action: z.literal("quest_evidence"), quest,
      attempts: z.strictObject({
        attempt_id: integer, room, state: attemptState, summary: z.string().nullable(), summary_digest: sha256.nullable(),
        claim_epoch: integer.nullable(), created_at: timestamp,
      }).array(),
      items: z.strictObject({
        item_id: integer, criterion: z.string(), reviewer: room.nullable(),
        verdict: z.enum(["pending", ...verdict.options]).nullable(),
      }).array(),
      progress: z.strictObject({
        progress_id: integer, attempt_id: integer, body: z.string(), body_digest: sha256, created_at: timestamp,
      }).array(),
      events: z.strictObject({
        event_id: integer, previous_state: questState.nullable(), state: questState, claim_epoch: integer, occurred_at: timestamp,
      }).array(),
    }),
    z.strictObject({
      ...tag, type, action: z.literal("quest_report"), quest_id: positiveId, attempt_id: positiveId,
      outcome: z.discriminatedUnion("kind", [
        z.strictObject({ kind: z.literal("progress"), progress_id: integer }),
        z.strictObject({ kind: z.literal("submitted") }),
        z.strictObject({ kind: z.literal("reviewed"), state: questState, successor_id: integer.nullable() }),
      ]),
    }),
  ]);
}

function magic<Tag extends z.ZodRawShape>(tag: Tag) {
  const type = z.literal("magic");

  return z.discriminatedUnion("action", [
    z.strictObject({ ...tag, type, action: z.literal("spell_list"), spells: spell.array() }),
    z.strictObject({ ...tag, type, action: z.literal("spell_upsert"), spell }),
    z.strictObject({ ...tag, type, action: z.literal("spell_casts_list"), casts: spellCast.array() }),
    z.strictObject({ ...tag, type, action: z.literal("spell_tier_chains_list"), chains: tierChain.array() }),
    z.strictObject({ ...tag, type, action: z.literal("spell_tier_chain_upsert"), chain: tierChain }),
    z.strictObject({ ...tag, type, action: z.literal("spell_eval_record"), eval: spellEval }),
    z.strictObject({ ...tag, type, action: z.literal("spell_eval_latest"), eval: spellEval.nullable() }),
  ]);
}

/** Replies of the organ families, tagged by type and then by action. */
export function organReplies<Tag extends z.ZodRawShape>(tag: Tag) {
  return [continuity(tag), library(tag), commons(tag), research(tag), quests(tag), magic(tag)] as const;
}
