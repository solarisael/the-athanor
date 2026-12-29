import { z } from "zod/v4";
import { castPhase, orihonMode, positiveId, reviewState, room, sha256, slug, text, topic, uuid } from "./inputs.ts";
import { organReplies } from "./organ-wire.ts";

// Never round a Rust i64/u64 identity or sequence into a different one.
const integer = z.int();
const count = integer.nonnegative();
const u16 = count.max(0xffff);
const chatText = text(32_768);

export const portableControl = z.discriminatedUnion("kind", [
  z.strictObject({ kind: z.literal("deliver"), text: chatText }),
  z.strictObject({ kind: z.enum(["interrupt", "compact", "close", "restart"]) }),
]);

export const portableReply = z.discriminatedUnion("action", [
  z.strictObject({ action: z.literal("attached"), instance_id: uuid, lease_secs: z.uint32() }),
  z.strictObject({ action: z.literal("heartbeat"), instance_id: uuid, lease_secs: z.uint32() }),
  z.strictObject({ action: z.literal("detached"), instance_id: uuid }),
  z.strictObject({ action: z.literal("status"), instances: uuid.array(), chat_recipient: uuid.nullable() }),
  z.strictObject({
    action: z.literal("chat_delivery"),
    messages: z.strictObject({ turn_id: uuid, text: chatText }).array(),
    controls: portableControl.array(),
  }),
  z.strictObject({ action: z.literal("control_queued"), instance_id: uuid }),
]);

const hits = z.strictObject({
  id: z.string(),
  title: z.string(),
  excerpt: z.string(),
  score: z.number(),
  amendments: z.string().array().optional(),
  neighbors: z.strictObject({
    thread: z.string(),
    direction: z.enum(["previous", "next"]),
    neighbor_id: positiveId,
    title: z.string(),
    excerpt: z.string(),
    authority_state: z.enum(["active", "superseded", "archived"]),
    superseded_by: positiveId.nullable(),
  }).array().optional(),
}).array();

const sayPhase = z.enum(["queued", "dispatched", "streaming", "settled", "timed_out", "refused"]);
const spiritState = z.enum(["active", "retired"]);
const knockStatus = z.enum(["pending", "claimed", "started", "completed", "failed", "expired"]);
const restartState = z.enum(["requested", "exiting", "claimed", "relaunching", "verified", "failed", "expired"]);
const workerPhase = z.enum(["reserved", "starting", "working", "handoff_pending", "settled", "retired"]);

const eventMeta = z.strictObject({ projection_id: slug, sequence: count, state_hash: sha256 });
const serverEvent = z.discriminatedUnion("type", [
  z.strictObject({ type: z.literal("recall_delta"), hits }),
  z.strictObject({ type: z.literal("receipt_delta"), request_id: uuid, operation: z.string() }),
  z.strictObject({ type: z.literal("chat_delta"), turn_id: uuid, phase: sayPhase, text: z.string() }),
  z.strictObject({ type: z.literal("spirit_changed"), room, state: spiritState }),
  z.strictObject({ type: z.literal("knock_delivered"), knock_id: uuid, from_room: room }),
]);

// Serde flattens the WebSocket body tag into each response. HTTP omits it.
function responses<Tag extends z.ZodRawShape>(tag: Tag) {
  return z.discriminatedUnion("type", [
    ...organReplies(tag),
    z.strictObject({
      ...tag, type: z.literal("health"), host_api: u16, schema_version: u16,
      mode: z.enum(["vault", "postgres"]), rooms: count,
    }),
    z.strictObject({ ...tag, type: z.literal("spirits"), rooms: room.array() }),
    z.strictObject({ ...tag, type: z.literal("insula"), transitions: count }),
    z.strictObject({ ...tag, type: z.literal("subscribed"), topic, sequence: count, snapshot: serverEvent.array() }),
    z.strictObject({ ...tag, type: z.literal("unsubscribed"), topic }),
    z.strictObject({ ...tag, type: z.literal("context_prepared"), text: z.string() }),
    z.strictObject({ ...tag, type: z.literal("portable"), reply: portableReply }),
    z.strictObject({ ...tag, type: z.literal("recall"), hits }),
    z.strictObject({ ...tag, type: z.literal("remember_write"), id: z.string() }),
    z.strictObject({ ...tag, type: z.literal("amend_memory"), id: integer }),
    z.strictObject({ ...tag, type: z.literal("canon_write"), id: integer }),
    z.strictObject({ ...tag, type: z.literal("hallway_post"), sequence: integer }),
    z.strictObject({ ...tag, type: z.literal("hallway_knock_create"), knock_id: uuid }),
    z.strictObject({ ...tag, type: z.literal("hallway_knock_step"), knock_id: uuid, status: knockStatus,
        letter: z.strictObject({ sequence: positiveId, hallway: z.string(), from_room: room, thread: z.string().nullable(), body: z.string() }).optional(),
    }),
    z.strictObject({ ...tag, type: z.literal("docket"), quest_id: integer, attempt_id: integer.nullable() }),
    z.strictObject({ ...tag, type: z.literal("restart"), intent_id: uuid, state: restartState }),
    z.strictObject({ ...tag, type: z.literal("giga_review"), candidate_id: positiveId, state: reviewState }),
    z.strictObject({ ...tag, type: z.literal("chat_say"), turn_id: uuid, phase: sayPhase }),
    z.strictObject({ ...tag, type: z.literal("orihon_mode_set"), mode: orihonMode }),
    z.strictObject({ ...tag, type: z.literal("spell_cast_record"), cast_id: uuid, phase: castPhase }),
    z.strictObject({ ...tag, type: z.literal("worker_step"), phase: workerPhase }),
    z.strictObject({ ...tag, type: z.literal("spirit_step"), room, state: spiritState }),
  ]);
}

export const serverResponse = responses({});

const retryableClasses = ["rate_limited", "timeout", "unavailable"] as const;
const failureClass = z.enum([
  ...retryableClasses, "invalid_input", "unauthorized", "forbidden", "not_found", "conflict",
  "illegal_transition", "precondition_failed", "outcome_unknown", "internal", "configuration", "not_permitted",
]);

export const failure = z.strictObject({
  class: failureClass,
  code: z.string(),
  message: z.string().transform(redactFailureMessage),
  retryable: z.boolean(),
  hop: z.strictObject({ layer: z.string(), file: z.string(), line: z.uint32() }),
}).refine(f => f.retryable === retryableClasses.some(c => c === f.class), {
  message: "Failure retry policy contradicts its class",
  path: ["retryable"],
});

export const serverEnvelope = z.strictObject({
  version: z.literal(1),
  request_id: uuid.nullable(),
  correlation_id: uuid.nullable(),
  body: z.discriminatedUnion("kind", [
    responses({ kind: z.literal("response") }),
    failure.safeExtend({ kind: z.literal("error") }),
    z.strictObject({ kind: z.literal("event"), meta: eventMeta, event: serverEvent }),
  ]),
}).refine(({ body, request_id, correlation_id }) => {
  if (body.kind === "event") return request_id === null && correlation_id === null;
  if (request_id === null) return body.kind === "error" && correlation_id === null;

  return true;
}, "Invalid Host envelope correlation");

export type ServerEnvelope = z.infer<typeof serverEnvelope>;
export type ServerResponse = z.infer<typeof serverResponse>;
export type ServerEvent = z.infer<typeof serverEvent>;
export type EventMeta = z.infer<typeof eventMeta>;
export type SubscriptionTopic = z.infer<typeof topic>;
export type PortableReply = z.infer<typeof portableReply>;
export type Failure = z.infer<typeof failure>;

// Failure::try_from also redacts on receipt. A pre-redacted value ends a key's scope.
function redactFailureMessage(message: string): string {
  let secret = false;
  const tokens = /\[REDACTED\]|(?:postgres(?:ql)?|nats|redis|amqp|mysql|mongodb|https?):\/\/[^\s"'()[\]{},;]*|[^\s"'()[\]{},;:=?&]+/gi;

  return message.replace(tokens, token => {
    if (token === "[REDACTED]") {
      secret = false;
      return token;
    }
    if (secret) {
      secret = false;
      return "[REDACTED]";
    }
    if (token.includes("://")) {
      if (!/^https?:/i.test(token) || token.includes("@")) return "[REDACTED]";

      return token.replace(/([?&](?:[\w-]*[_-])?(?:token|password|passwd|apikey|api_key|secret)=)[^&]*/gi, "$1[REDACTED]");
    }
    if (/^(?:sk-|ghp_|gho_|github_pat_|akia|aiza|xoxb-|eyj)/i.test(token)) return "[REDACTED]";

    secret = /^(?:bearer|basic|password|passwd|token|api_key|apikey|secret)$|(?:_password|_key_id|[_-](?:token|secret|key))$/i.test(token);

    return token;
  });
}
