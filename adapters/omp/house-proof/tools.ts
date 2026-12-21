// Tool registration for the OMP adapter.
// Silhouette: expose room/substrate tools; keep hook wiring out of tool bodies.

import { createHash } from "node:crypto";

import { parentContextRequest, recallWithRouting } from "./recall.ts";
import {
  loadRoomState,
  patchRoomState,
  requireRoomBinding,
  requireRoomContext,
  roomCapability,
  statePathForRoom,
} from "./room.ts";
import { RECALL_POLICY_MODES, RecallPolicyHostClient, RecallPolicyHostUnavailable } from "./recall-policy.ts";
import { hostHouseId, hostSessionIdentity, type HostBinding } from "./host.ts";
import { topLevelSession } from "./top-level-session-fence.ts";
import { PAPER_BOAT_GUIDANCE } from "./paper-boat.ts";
import { boatCast } from "./boat-door.ts";
import { closePresence, responseDigest } from "./presence.ts";
import { applyRecallViewport } from "./context.ts";
import { resolveJudgmentCredential } from "./judgment-host.ts";
import { kittenLineageDiagnostics } from "../kitten-lineage.ts";
import { queryAnamnesis, formatAnamnesisContext } from "./anamnesis.ts";
import {
  catchBoat,
  sleepBoat,
  substrateHealth,
} from "./substrate.ts";
import { requestOrgan, organFailure, OrganError, type OrganOperation } from "./organ.ts";
import { dispatchHouse, familiarStatus, laneStatus, writeSpellbook } from "./routing.ts";
import { WRITE_TIMEOUT_MS } from "./constants.ts";
import {
  beginHouseToolFeedback,
  completeHouseToolFeedback,
  createToolRenderers,
  emitToolUpdate,
  normalizeToolResponse,
  toolThrown,
} from "./feedback.ts";
import {
  GIGA_OMP_ROOM_BINDING,
  gigaTransportFailure,
  requestGigaCandidateList,
  requestGigaHealth,
  requestGigaQueueMaintenance,
  requestGigaPromote,
  requestGigaReview,
  type GigaPromotionTarget,
  type GigaSafeReviewState,
  type GigaHealthResult,
} from "../giga.ts";
import { registerRestartDoor } from "./restart-door.ts";
import {
  homeResource,
  homeSessionStatus,
  issueSessionCommand,
  SESSION_COMMAND_KINDS,
  sessionCommandStatus,
} from "./session.ts";
import { PortableSessionError } from "./session-transport.ts";
import { childTranscriptFile, readRecordedImages, readTranscriptPage, sessionFileById } from "./orihon/transcript.ts";

// Host session answers travel verbatim; a refusal keeps the Host's own code
// (revision_conflict carries currentRevision, path_invalid names traversal)
// because canonicalError lifts the nested `error` object (feedback.ts).
async function sessionToolResult(work: () => Promise<Record<string, unknown>>) {
  try {
    const result = await work();
    return { content: [{ type: "text", text: JSON.stringify(result, null, 2) }], details: result };
  } catch (error) {
    const refusal = error instanceof PortableSessionError
      ? { ok: false, error: { ...(error.detail ?? {}), code: error.code, message: error.message } }
      : { ok: false, error: { code: "failed", message: error instanceof Error ? error.message : String(error) } };
    return { isError: true, content: [{ type: "text", text: JSON.stringify(refusal, null, 2) }], details: refusal };
  }
}

// The Host requires a UUID commandId. Deriving it from the tool call id keeps
// a replayed tool call on the same command.
function commandIdFor(toolCallId: string): string {
  const hex = createHash("sha256").update(`session_control\0${toolCallId}`).digest("hex");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-4${hex.slice(13, 16)}-${((parseInt(hex[16], 16) & 3) | 8).toString(16)}${hex.slice(17, 20)}-${hex.slice(20, 32)}`;
}

const LANE_STATUS_HEALTH_TIMEOUT_MS = 3_000;
const DESIGN_DOCUMENT_TYPES = new Set(["token", "component", "contract", "guideline"]);

// Tools act as the session's attached or launched home. An ordinary harness
// session has none, and every room tool refuses it with the `/spirit` remedy.
function hostBinding(ctx: any) {
  const { context, binding } = requireRoomBinding(ctx);
  return { binding, effectiveRoomDir: context.effectiveRoomDir };
}

function toolRefusal(message: string, tool: string) {
  const refusal = { ok: false, code: "invalid_params", message, tool };
  return { isError: true, content: [{ type: "text", text: JSON.stringify(refusal, null, 2) }], details: refusal };
}

// A child's own log is its OMP transcript under the reporting session's
// artifacts directory. The Host returns {session, sourceSession} it verified
// from stored work records; the file is proven by its header before any page
// is read, and no client-supplied path ever reaches the Host.
async function childLogPage(ctx: any, zoomed: Record<string, unknown>, offset: number): Promise<Record<string, unknown>> {
  const children = Array.isArray(zoomed.children) ? zoomed.children as Array<Record<string, unknown>> : [];
  const name = String(zoomed.name ?? "");
  if (!children.length) return { ok: false, error: { code: "child_unknown", message: `no stored work record names a child "${name}"` }, name };
  const currentFile = String(ctx?.sessionManager?.getSessionFile?.() ?? "");
  const currentSession = hostSessionIdentity(ctx);
  if (!currentFile) return { ok: false, error: { code: "transcript_unavailable", message: "this session has no transcript file to locate children from" }, name, children };
  const newest = [...children].sort((a, b) => Number(b.seq ?? 0) - Number(a.seq ?? 0))[0];
  const session = String(newest.session ?? "");
  const reporting = sessionFileById(currentFile, currentSession, String(newest.sourceSession ?? ""));
  const file = reporting && session ? childTranscriptFile(reporting, name, session) : null;
  if (!file) {
    return { ok: false, error: { code: "transcript_unavailable", message: `the transcript of child ${session} is not under the reporting session's artifacts` }, name, children };
  }
  try {
    const page = await readTranscriptPage(file, session, offset);
    return { ok: true, authority: "provenance", name, child: newest, others: children.filter((child) => child !== newest), ...page };
  } catch (error) {
    return { ok: false, error: { code: "transcript_unreadable", message: error instanceof Error ? error.message : String(error) }, name, children };
  }
}

// Docket writes carry an operation-scoped room capability. It is resolved from
// the room the caller is standing in, never accepted as a parameter and never
// echoed into a receipt, so no spirit can borrow another room's authority by
// typing one. An unprovisioned room refuses here, before the substrate call.
const DOCKET_WRITE_GATE = "docket_write capability";

function docketWriteBinding(ctx: any) {
  const { binding, effectiveRoomDir } = hostBinding(ctx);
  return { binding, capability: roomCapability(effectiveRoomDir) };
}

// Docket accepts writes only from the authenticated top-level OMP session.
function refuseWorkerHands(gate: string) {
  return refuseDocket(
    "worker_hands_off",
    gate,
    "docket writes require the top-level session; worker evidence enters through the spirit's hand",
  );
}

export function workerAtTheDoor(
  _ctx: any,
  binding: { room: string; session: string },
): boolean {
  const holder = topLevelSession(binding.room);
  if (!holder) return true;
  return binding.session !== holder;
}

export async function closePresenceAndSleep(
  binding: { room: string; spirit: string; session: string },
  body: string,
  signal: AbortSignal | undefined,
  close = closePresence,
  writeBoat = sleepBoat,
) {
  let closedBody = body;
  try {
    const closed = await close(
      binding,
      {
        frameId: "",
        body,
        // The Host owns the ledger this boat is sealed against. All the
        // caller asserts is the Presence frame version it was built for.
        frameVersion: 1,
      },
      `presence-close:${responseDigest(body)}`,
      signal,
    );
    closedBody = String(closed.body ?? body);
  } catch (error) {
    console.warn(`[athanor] Presence close degraded: ${error instanceof Error ? error.message : String(error)}`);
  }
  return writeBoat(binding, closedBody, { signal });
}

function refuseDocket(code: string, gate: string, error: string) {
  const result = { ok: false, code, gate, error };
  return {
    isError: true,
    content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
    details: result,
  };
}

function refuseUnprovisionedRoom() {
  return refuseDocket("capability_not_provisioned", DOCKET_WRITE_GATE, "room capability not provisioned");
}

// A Docket row belongs to a House. The caller may name one; otherwise the
// installation's own House id answers. Nothing is invented when neither does.
function docketHouseId(requested: unknown) {
  return (typeof requested === "string" ? requested.trim() : "") || hostHouseId();
}



export async function writeRustCanon({ binding, room, signal, ...params }) {
  return requestRustDomain(binding, "canon_write", params, signal, true, room);
}

export async function readRustCanon({ binding, room, signal, ...params }) {
  return requestRustDomain(binding, "canon_read", params, signal, false, room);
}

export async function writeRustMemory({ binding, room, title, body, threads, continues, supersedes, amends = undefined, project = undefined, scope = undefined, backup = undefined, signal }) {
  try {
    const value = await requestOrgan(binding, "remember", {
      kind: "memory", title, body, threads, continues, supersedes, amends, project, scope, backup,
    }, { signal, timeoutMs: WRITE_TIMEOUT_MS, write: true, targetScope: targetScope(binding, room) });
    return { ok: true, ...value, id: value.memory_id, sourcePath: value.source_path };
  } catch (error) {
    return organFailure(error);
  }
}

async function writeRustLesson({ binding, room, kind, title, body, fields, backup, signal }) {
  try {
    const value = await requestOrgan(binding, "remember", {
      kind, title, body,
      shape: fields.shape,
      voice: fields.voice,
      register: fields.register,
      scope: fields.scope,
      project: fields.project,
      proofPattern: fields.proofPattern,
      triggerContext: fields.triggerContext,
      exampleText: fields.exampleText,
      sourceMemoryPath: fields.sourceMemoryPath,
      languageKeys: fields.languageKeys,
      technologyKeys: fields.technologyKeys,
      tags: fields.tags,
      threadKeys: fields.threadKeys,
      condition: fields.condition,
      astCondition: fields.astCondition,
      triggerScope: fields.triggerScope,
      interruptMode: fields.interruptMode,
      repeatCooldownSecs: fields.repeatCooldownSecs,
      backup,
    }, { signal, timeoutMs: WRITE_TIMEOUT_MS, write: true, targetScope: targetScope(binding, room) });
    return { ok: true, ...value, id: value.lesson_id };
  } catch (error) {
    return organFailure(error);
  }
}

function targetScope(binding: HostBinding, room?: string): "room" | "house" {
  if (room === "house") return "house";
  if (room && room !== binding.room) throw new Error("foreign room target refused");
  return "room";
}

async function requestRustDomain(
  binding: HostBinding,
  method: OrganOperation,
  params: Record<string, unknown>,
  signal?: AbortSignal,
  write = false,
  room?: string,
) {
  try {
    return await requestOrgan(binding, method, params, {
      signal, timeoutMs: WRITE_TIMEOUT_MS, write, targetScope: targetScope(binding, room),
    });
  } catch (error) {
    return organFailure(error);
  }
}

async function writeRustAnamnesis({ binding, payload, signal }) {
  const operation = payload?.operation;
  try {
    const value = await requestOrgan(binding, "anamnesis_write", payload, {
      signal, timeoutMs: WRITE_TIMEOUT_MS, write: true,
    });
    if (value.ok !== true || value.operation !== operation || value.room !== binding.room
      || typeof value.title !== "string"
      || (operation === "add" && value.kind !== "pillar" && value.kind !== "cycle")
      || (operation === "append-rep" && (!Number.isInteger(value.repNumber) || Number(value.repNumber) < 1))
      || value.durable !== true || value.authority !== "postgres"
      || !Array.isArray(value.warnings) || !value.warnings.every((warning) => typeof warning === "string")) {
      throw new OrganError("Rust anamnesis write outcome is unknown after dispatch", "outcome_unknown", false, {
        execution: { request_dispatched: true, write_outcome: "unknown", retry: "reconcile_first" },
      });
    }
    return { ok: true, ...value };
  } catch (error) {
    return organFailure(error);
  }
}

export function normalizeGigaHealth(result: GigaHealthResult) {
  const dead = [
    !result.capture_enabled && "capture disabled",
    !result.store_healthy && "store unhealthy",
    !result.classifier_enabled && "classifier disabled",
    result.classifier.consecutive_failures > 0
      && `classifier failing (${result.classifier.consecutive_failures} consecutive)`,
  ].filter(Boolean);
  const output = { ok: dead.length === 0, dead, ...result };
  return {
    isError: !output.ok,
    content: [{ type: "text", text: JSON.stringify(output, null, 2) }],
    details: output,
  };
}

function refuseToolResult(error) {
  const result = { ok: false, error };
  return {
    isError: true,
    content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
    details: result,
  };
}

function gigaToolFailure(error) {
  const failure = gigaTransportFailure(error);
  const result = {
    ok: false,
    status: "error",
    code: failure.code,
    error: failure.message,
    message: failure.message,
    retryable: failure.retryable,
    details: failure.details ?? {},
  };
  return {
    isError: true,
    content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
    details: result,
  };
}


// OMP removes an unknown key from a strict schema before `execute` and
// reports success. A plain object schema passes the key through, so the
// refusal lives here and the tool schemas stay non-strict.
//
// `pi.zod` in OMP is not Zod: an object schema has no `shape`, and its keys
// are in `ir.props`. The tests use real Zod, so both layouts are read.
export function schemaArgumentKeys(parameters) {
  if (parameters?.shape) return Object.keys(parameters.shape);

  const props = parameters?.ir?.props;

  if (Array.isArray(props)) return props.map(prop => prop.key);

  return undefined;
}

// enough: root keys only; check nested objects when a nested key is dropped.
export function unknownArgumentKeys(known, params) {
  if (params === null || typeof params !== "object") return [];

  return Object.keys(params).filter(key => !known.includes(key));
}

export function registerHouseTool(pi, definition) {
  const execute = definition.execute;
  const renderers = createToolRenderers(definition.label, definition.name);
  const known = schemaArgumentKeys(definition.parameters);

  if (!known) {
    throw new Error(
      `${definition.name}: cannot read the argument keys of the schema, so unknown keys cannot be refused`,
    );
  }

  pi.registerTool({
    ...definition,
    ...renderers,
    async execute(toolCallId, params, signal, onUpdate, ctx) {
      emitToolUpdate(onUpdate, definition.name);
      beginHouseToolFeedback(ctx, definition.label);
      const unknown = unknownArgumentKeys(known, params);

      if (unknown.length > 0) {
        const accepted = known.length > 0 ? `It accepts: ${known.join(", ")}.` : "It accepts no arguments.";
        const result = refuseToolResult(
          `${definition.name} does not accept: ${unknown.join(", ")}. ${accepted}`,
        );
        completeHouseToolFeedback(ctx, definition.label, result);
        return result;
      }

      try {
        const result = normalizeToolResponse(
          await execute(toolCallId, params, signal, onUpdate, ctx),
          definition.name,
        );
        completeHouseToolFeedback(ctx, definition.label, result);
        return result;
      } catch (error) {
        const result = toolThrown(error, definition.name);
        completeHouseToolFeedback(ctx, definition.label, result);
        return result;
      }
    },
  });
}


// OMP refuses a mounted tool command from a foreign shell cwd when a parameter
// name looks like a path unless its JSON schema sets `"x-omp-path": false`.
// `pi.zod` in OMP has no schema-metadata method, so wrap via `pi.arktype.withJsonSchema`
// while preserving `isOptional` for `z.object`. Real Zod in tests has no `pi.arktype`.
function nonLocalPath(pi, schema) {
  const withJsonSchema = pi?.arktype?.withJsonSchema;

  if (typeof withJsonSchema !== "function" || typeof schema?.toJsonSchema !== "function") {
    return schema;
  }

  const wrapped = withJsonSchema(schema, {
    ...schema.toJsonSchema(),
    "x-omp-path": false,
  });

  if (schema.isOptional) {
    Object.defineProperty(wrapped, "isOptional", { value: true, enumerable: false });
  }

  return wrapped;
}


export function registerSolarisaelTools(pi, release) {
  const z = pi.zod;
  const dispatchScope = z.object({
    projectRoot: z.string().optional().describe("Absolute directory of the project this worker is assigned."),
    stages: z.array(z.enum(["start", "plan", "build", "prove", "ship"])).optional().describe("Additional project stages (for example ship); cannot remove mandatory stages."),
    roomOnly: z.boolean().optional().describe("True only for a genuinely nonproject quest. Mutually exclusive with projectRoot and stages."),
  }).optional().describe("Project scope for this task slot. Omit only to inherit a staged workspace.");
  const extraLessonBodies = z.array(z.string()).optional().describe("Optional complete task-specific lesson bodies. Project-stage lessons are fetched independently at worker enrollment.");
  const foldReference = z.object({
    level: z.number().int().min(0).max(62),
    index: z.number().int().min(0).max(Number.MAX_SAFE_INTEGER),
    sourceDigest: z.string().regex(/^[0-9a-f]{64}$/),
    recipeDigest: z.string().regex(/^[0-9a-f]{64}$/),
  });

  registerHouseTool(pi, {
    name: "orihon",
    label: "Athanor Orihon",
    description: "Search archived user pages by query. Read an exact page by turnNo, or read by sequence or day. Leave unused fields null or omitted. Never combine a query with read bounds. Orihon returns provenance, not memory or canon.",
    parameters: z.object({
      query: z.string().nullable().optional().describe("Search terms, or null when reading."),
      afterSeq: z.number().int().min(0).max(Number.MAX_SAFE_INTEGER).nullable().optional().describe("Read after this room sequence, or null."),
      untilSeq: z.number().int().min(0).max(Number.MAX_SAFE_INTEGER).nullable().optional().describe("Stop at this room sequence, inclusive, or null."),
      turnNo: z.number().int().min(0).max(Number.MAX_SAFE_INTEGER).nullable().optional().describe("Read this room page ordinal, or null."),
      day: z.string().regex(/^\d{4}-\d{2}-\d{2}$/).nullable().optional().describe("Read this UTC source day, YYYY-MM-DD, or null."),
      limit: z.number().int().min(1).max(4294967295).nullable().optional().describe("Maximum rows, or null for the Host default."),
    }),
    approval: "read",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const binding = hostBinding(ctx).binding;
      const bounds = Object.fromEntries(Object.entries(params).filter(([, value]) => value != null));
      const request = bounds.query === undefined ? bounds : {
        ...bounds,
        credential: await resolveJudgmentCredential(ctx, binding, signal),
      };
      const result = await requestRustDomain(binding, "orihon", request, signal, false);
      return {
        isError: result.ok !== true,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  // The live chat view names lines `id+n`; zoom opens one line, one message, or a child's own log.
  registerHouseTool(pi, {
    name: "zoom",
    label: "Athanor Zoom",
    description: [
      "Open a line of the Orihon fold-mode <chat> view. zoom(id, n) with n > 1 gives the two lines it was made from;",
      "zoom(id, 1) gives message id whole; add rawOffset to page the exact audit text behind a folded tool call.",
      "zoom(name) gives a task child's own log, the private steps behind its [name] report; offset pages it.",
      "Requires Orihon fold mode for id/n (use `orihon` in log mode). Use one selector; leave unused fields null or omitted. Summaries are derived provenance.",
    ].join("\n"),
    parameters: z.object({
      id: z.number().int().min(0).max(Number.MAX_SAFE_INTEGER).nullable().optional().describe("First message of the line, or null for a child log."),
      n: z.number().int().min(1).max(2 ** 40).nullable().optional().describe("Number of messages as a power of two. Use 1 for an original, null for a child log."),
      rawOffset: z.number().int().min(0).max(Number.MAX_SAFE_INTEGER).nullable().optional().describe("Byte offset for raw audit text. Use null for the original line."),
      name: z.string().min(1).max(200).nullable().optional().describe("Child report name, or null for a message."),
      offset: z.number().int().min(0).max(Number.MAX_SAFE_INTEGER).nullable().optional().describe("Child log offset, or null. Continue at nextOffset."),
    }),
    approval: "read",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const binding = hostBinding(ctx).binding;
      const byName = params.name != null;
      if (byName === (params.id != null && params.n != null)
        || (byName && (params.id != null || params.n != null || params.rawOffset != null))
        || (!byName && params.offset != null)) {
        return toolRefusal("zoom takes either id and n, or name", "zoom");
      }
      if (byName) {
        const result = await requestRustDomain(binding, "orihon_zoom", { name: params.name }, signal, false);
        if (result.ok !== true) return { isError: true, content: [{ type: "text", text: JSON.stringify(result, null, 2) }], details: result };
        const page = await childLogPage(ctx, result, params.offset ?? 0);
        return { isError: page.ok !== true, content: [{ type: "text", text: JSON.stringify(page, null, 2) }], details: page };
      }
      const request = params.rawOffset == null ? { id: params.id, n: params.n } : { id: params.id, n: params.n, rawOffset: params.rawOffset };
      const result = await requestRustDomain(binding, "orihon_zoom", request, signal, false);
      const record = result.record as Record<string, unknown> | undefined;
      if (result.ok === true && params.n === 1 && params.rawOffset == null
        && record?.speaker === "OMP image attachments") {
        try {
          const manifest = JSON.parse(String(result.text));
          if (typeof manifest.sourceEntry !== "string" || !Array.isArray(manifest.images)
            || !String(record.sourceId).startsWith(`${manifest.sourceEntry}:images:`)) {
            throw new Error("image manifest does not match its recorded source");
          }
          const sourceSession = String(record.sourceSession ?? "");
          const currentFile = String(ctx?.sessionManager?.getSessionFile?.() ?? "");
          const file = currentFile && sessionFileById(currentFile, hostSessionIdentity(ctx), sourceSession);
          if (!file) throw new Error("the original image transcript is unavailable");
          const images = await readRecordedImages(file, sourceSession, manifest.sourceEntry, manifest.images);
          return {
            isError: false,
            content: [{ type: "text", text: JSON.stringify(result, null, 2) }, ...images],
            details: result,
          };
        } catch (error) {
          return {
            isError: true,
            content: [{ type: "text", text: JSON.stringify({
              ...result, ok: false, imageError: error instanceof Error ? error.message : String(error),
            }, null, 2) }],
            details: result,
          };
        }
      }
      return {
        isError: result.ok !== true,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "date",
    label: "Athanor Date",
    description: "The date and time of message id in the Orihon fold-mode <chat> view (use `orihon` for archived timestamps in log mode).",
    parameters: z.object({
      id: z.number().int().min(0).max(Number.MAX_SAFE_INTEGER).describe("A message id from a view line."),
    }),
    approval: "read",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const result = await requestRustDomain(hostBinding(ctx).binding, "orihon_date", { id: params.id }, signal, false);
      return {
        isError: result.ok !== true,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "unfold",
    label: "Athanor Unfold",
    description: "Open an exact Orihon fold revision into its two children, or read its original page/message records. Summaries are derived provenance.",
    parameters: z.object({
      reference: foldReference,
      afterSeq: z.number().int().min(0).max(Number.MAX_SAFE_INTEGER).optional(),
      limit: z.number().int().min(1).max(4294967295).optional(),
    }),
    approval: "read",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const result = await requestRustDomain(hostBinding(ctx).binding, "unfold", params, signal, false);
      return {
        isError: result.ok !== true,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "recall",
    label: "Athanor Recall",
    description: [
      "Search curated memories, canon, and taxonomy in the active Athanor store (use `canon_read` for exact entity lookup by ID/name/subject, and `orihon` for archived conversation turns).",
      "Search in natural language when uncertain about names, people, projects, dated decisions, or prior context. Follow thread or `amendedBy` links by recalling exact IDs (e.g. `memory 2935`).",
      "If no canonical match returns, state the gap honestly instead of extrapolating from adjacent matches.",
    ].join("\n"),
    parameters: z.object({
      query: z.string().describe("Specific natural-language memory/canon query in the room's own vocabulary; name the person, project, event, date, or decision you are trying to recognize."),
      limit: z.number().int().min(1).max(4294967295).default(12).describe("Maximum memory records and results per retrieval lane. Choose a positive integer; default 12."),
      semanticMinSimilarity: z.number().min(0).max(1).optional().describe("Minimum semantic similarity, from 0 through 1. Omit for the native default."),
      contentMinSimilarity: z.number().min(0).max(1).optional().describe("Minimum lexical similarity, from 0 through 1. Omit for the native default."),
    }),
    approval: "read",
    async execute(toolCallId, params, _signal, _onUpdate, ctx) {
      const contextRequest = parentContextRequest(ctx);
      if (contextRequest) {
        return {
          isError: true,
          content: [{ type: "text", text: contextRequest }],
          details: { ok: false, code: "ask_parent_context" },
        };
      }
      const { room, spirit } = requireRoomContext(ctx);
      const session = hostSessionIdentity(ctx);
      try {
        const recalled = await recallWithRouting(room, params.query, {
          binding: { room, spirit, session },
          signal: _signal,
          temporalDecay: false,
          projection: "manual",
          limit: params.limit,
          semanticMinSimilarity: params.semanticMinSimilarity,
          contentMinSimilarity: params.contentMinSimilarity,
        });
        if (!recalled.ok) {
          return {
            isError: true,
            content: [{ type: "text", text: JSON.stringify(recalled.result, null, 2) }],
            details: { room, ok: false },
          };
        }
        const viewport = await applyRecallViewport(
          { room, spirit, session },
          recalled.result,
          "manual",
          `${toolCallId}:manual-viewport`,
        );
        const compact = viewport.presentation;
        return {
          content: [{ type: "text", text: JSON.stringify(compact, null, 2) }],
          details: { room, ok: Boolean(compact.ok), found: Boolean(compact.found) },
        };
      } catch (err) {
        return {
          isError: true,
          content: [{ type: "text", text: `Athanor recall failed: ${err?.message || String(err)}` }],
          details: { room, error: err?.message || String(err) },
        };
      }
    },
  });
  registerHouseTool(pi, {
    name: "canon_read",
    label: "Athanor Canon Read",
    description: [
      "Read an exact PostgreSQL-authoritative canon entity by ID or active name.",
      "With subject and name, read one fact about that person; subject alone lists that person's visible facts in this room and house. An id does not combine with a subject.",
      "Set includeHistory to recover the complete retained correction/rename lineage.",
    ].join("\n"),
    parameters: z.object({
      id: z.string().regex(/^[1-9]\d*$/).optional()
        .describe("Exact PostgreSQL canon entity ID. Does not combine with name or subject."),
      name: z.string().optional()
        .describe("Exact active canon name or alias. Combine with subject to read one person's fact, never with id."),
      subject: z.string().optional()
        .describe("Registered operator key of the person the facts are about. Alone, lists visible facts in this room and house; does not combine with id."),
      includeHistory: z.boolean().optional()
        .describe("Follow supersession links in both directions and return every retained authority row."),
      room: z.enum(["house"]).optional()
        .describe("Omit for this room; use house only for shared House canon."),
    }),
    approval: "read",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const { room } = requireRoomContext(ctx);
      const result = await readRustCanon({
        binding: hostBinding(ctx).binding,
        room: params.room === "house" ? "house" : room,
        id: params.id,
        name: params.name,
        subject: params.subject,
        includeHistory: params.includeHistory,
        signal,
      });
      return {
        isError: result.ok !== true,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "canon_write",
    label: "Athanor Canon Write",
    description: [
      "Create a PostgreSQL-authoritative active canon entity (typed canon store, distinct from `remember`). Never overwrites by name.",
      "Corrections and renames list predecessor IDs in `supersedes`; older rows stay recoverable via `canon_read` history.",
      "Scope defaults to `private` when `subject` is set (writable only by that subject), otherwise `company` (visible to everyone).",
    ].join("\n"),
    parameters: z.object({
      name: z.string().describe("The new active canonical name."),
      kind: z.string().describe("The entity's explicit canon type."),
      summary: z.string().describe("The complete current canonical assertion."),
      subject: z.string().optional().describe("Registered operator key of the person this fact is about; requires a Host operator."),
      scope: z.enum(["company", "private"]).optional()
        .describe("Who can read the fact: `company` (everyone) or `private` (only the subject; requires `subject`). Defaults to `private` with `subject`, else `company`."),
      aliases: z.array(z.string()).optional().describe("Exact alternate names."),
      searchBoost: z.string().optional().describe("Additional deterministic lexical retrieval terms."),
      weighty: z.boolean().optional().describe("Whether active recall should prioritize this entity."),
      pointerFiles: nonLocalPath(pi, z.array(z.object({
        file: z.string(),
        lines: z.array(z.number()).optional(),
      }).strict()).optional().describe("Attributed source pointers; each optional line pair is [start,end].")),
      summaryAsOf: z.string().regex(/^\d{4}-\d{2}-\d{2}$/).optional()
        .describe("Date through which the assertion is current, YYYY-MM-DD."),
      supersedes: z.array(z.string().regex(/^[1-9]\d*$/)).optional()
        .describe("Explicit active canon entity IDs corrected or renamed by this write."),
      room: z.enum(["house"]).optional()
        .describe("Omit for this room; use house only for shared House canon."),
    }),
    approval: "write",
    async execute(toolCallId, params, signal, _onUpdate, ctx) {
      const { room, spirit, operator } = requireRoomContext(ctx);
      const result = await writeRustCanon({
        binding: hostBinding(ctx).binding,
        room: params.room === "house" ? "house" : room,
        name: params.name,
        kind: params.kind,
        summary: params.summary,
        subject: params.subject,
        scope: params.scope,
        aliases: params.aliases,
        searchBoost: params.searchBoost,
        weighty: params.weighty,
        pointerFiles: params.pointerFiles,
        summaryAsOf: params.summaryAsOf,
        supersedes: params.supersedes,
        attribution: { actor: spirit, origin: `omp:${operator}:${toolCallId}` },
        signal,
      });
      return {
        isError: result.ok !== true,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });


  registerHouseTool(pi, {
    name: "remember",
    label: "Athanor Remember",
    description: [
      "Write a standalone durable memory or typed lesson to PostgreSQL (use `canon_write` for canonical entity facts).",
      "Write in the room's natural voice with concrete names, details, receipts, and uncertainty — source paths are provenance, never a substitute for the body.",
      "To update or correct part of an older memory, use `amends` (keeps older memory's history and retrieval authority); use `supersedes` only to replace a true duplicate.",
    ].join("\n"),
    parameters: z.object({
      title: z.string().describe("Short retrieval-bearing title in the room's natural vocabulary."),
      body: z.string().describe("Standalone Markdown in the room's natural voice with concrete facts, receipts, and context. For lessons: state the reusable rule and observed proof."),
      backup: z.boolean().optional().describe("Create a backup after this write (default false)."),
      kind: z.enum(["memory", "coding-lesson", "project-lesson", "writing-lesson", "design-lesson", "audio-lesson"]).optional()
        .describe("Destination store: `memory` (default), `coding-lesson`, `project-lesson` (requires `project`), `writing-lesson`, `design-lesson`, or `audio-lesson`."),
      room: z.enum(["house"]).optional()
        .describe("memory only: omit for this room, or `house` for shared House commons."),
      threads: z.array(z.string()).optional().describe("memory only: thread keys (`concept / variant`)."),
      threadKeys: z.array(z.string()).optional().describe("lesson kinds: lesson-thread keys."),
      supersedes: z.array(z.string()).optional().describe("memory only: numeric IDs of true duplicates replaced by this write (use `amends` for partial updates)."),
      amends: z.array(z.object({
        memoryId: z.string().regex(/^[1-9]\d*$/),
        changed: z.string().min(1).max(500),
        keeps: z.string().max(500).optional(),
      })).optional().describe("memory only: older same-room memories updated by this write (`changed`: what changed, <=500 chars; `keeps`: what only the older memory holds)."),
      continues: z.array(z.object({
        thread: z.string(),
        previousMemoryId: z.string().regex(/^[1-9]\d*$/),
      })).optional().describe("memory only: explicit predecessor per thread (must also appear in `threads`; omitted threads continue the latest earlier member)."),
      shape: z.string().optional().describe("lesson kinds: shape taxonomy value (e.g. process, clarity, structure, verification, refusal, naming)."),
      voice: z.string().optional().describe("coding, writing, or design lessons: voice (e.g. craft, room-style)."),
      register: z.array(z.string()).optional().describe("writing/design lessons: contexts where the rule applies."),
      scope: z.string().optional().describe("memory: `company`, `up` (default when operator is known), or `private`. coding-lesson: `house` or a room name."),
      project: z.string().optional().describe("Lowercase kebab-case project key (<=80 chars, no `--`). For `memory`, stores in shared House memory; required for `project-lesson`; optional for `coding-lesson`."),
      proofPattern: z.string().optional().describe("coding, project, or design lessons: proof pattern."),
      triggerContext: z.string().optional().describe("lesson kinds: when the lesson applies and should be retrieved."),
      exampleText: z.string().optional().describe("writing/design lessons: example text."),
      languageKeys: z.array(z.string()).optional().describe("coding/project lessons: language slugs for retrieval eligibility."),
      technologyKeys: z.array(z.string()).optional().describe("coding/project lessons: technology slugs for retrieval eligibility."),
      tags: z.array(z.string()).optional().describe("lesson kinds: tags."),
      sourceMemoryPath: nonLocalPath(pi, z.string().optional().describe("lesson kinds: provenance path of the source memory.")),
      condition: z.array(z.string()).optional().describe("lesson kinds (OMP runtime only): TTSR regex patterns."),
      astCondition: z.array(z.string()).optional().describe("lesson kinds (OMP runtime only): TTSR ast-grep patterns."),
      triggerScope: z.array(z.string()).optional().describe("lesson kinds (OMP runtime only): scopes (`text`, `tool`, `tool:<name>`)."),
      interruptMode: z.enum(["block", "remind"]).optional().describe("lesson kinds (OMP runtime only): `block` holds matching edits/writes; `remind` injects without interrupting."),
      repeatCooldownSecs: z.number().optional().describe("lesson kinds (OMP runtime only): stored cooldown metadata."),
    }),
    approval: "write",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const { room } = requireRoomContext(ctx);
      const kind = params.kind || "memory";
      const result = kind === "memory"
        ? await writeRustMemory({
            binding: hostBinding(ctx).binding,
            room: params.room === "house" ? "house" : room,
            title: params.title,
            body: params.body,
            project: params.project,
            threads: params.threads,
            continues: params.continues,
            supersedes: params.supersedes,
            amends: params.amends,
            scope: params.scope,
            backup: params.backup,
            signal,
          })
        : await writeRustLesson({
            binding: hostBinding(ctx).binding,
            room,
            kind,
            title: params.title,
            body: params.body,
            fields: {
              shape: params.shape,
              voice: params.voice,
              register: params.register,
              scope: params.scope,
              project: params.project,
              proofPattern: params.proofPattern,
              triggerContext: params.triggerContext,
              exampleText: params.exampleText,
              languageKeys: params.languageKeys,
              technologyKeys: params.technologyKeys,
              threadKeys: params.threadKeys,
              tags: params.tags,
              sourceMemoryPath: params.sourceMemoryPath,
              condition: params.condition,
              astCondition: params.astCondition,
              triggerScope: params.triggerScope,
              interruptMode: params.interruptMode,
              repeatCooldownSecs: params.repeatCooldownSecs,
            },
            backup: params.backup,
            signal,
          });
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "thread_memories",
    label: "Athanor Thread Memories",
    description: [
      "Add existing memories to one thread without changing their titles or bodies (use `remember` with `amends` to update memory facts, `supersedes` only for duplicates, and `unthread_memories` to remove from a thread).",
      "All IDs must be readable in the target room; any unknown ID refuses the call.",
    ].join("\n"),
    parameters: z.object({
      thread: z.string().describe("Thread key, 'concept / variant / variant'."),
      memoryIds: z.array(z.string().regex(/^[1-9]\d*$/)).min(1)
        .describe("Positive numeric memory IDs to add to the thread."),
      room: z.enum(["house"]).optional()
        .describe("Omit for this room. 'house' targets memories in the House commons."),
    }),
    approval: "write",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const result = await requestRustDomain(hostBinding(ctx).binding, "memory_thread_join", {
        thread: params.thread,
        memoryIds: params.memoryIds,
      }, signal, true, params.room);
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "unthread_memories",
    label: "Athanor Unthread Memories",
    description: [
      "Remove memories from one thread. Use it when a memory joined a thread by mistake.",
      "The tool archives each membership with the reason and the operator. It does not delete the membership history, and it does not change a title or a body.",
      "The successors of a removed memory continue from its predecessor. The archive keeps the old links. A removed first member leaves its successors as first members.",
      "All IDs must be memories that this room can read in the target room. One unknown ID refuses the full call. A repeat call is safe.",
      "The receipt shows wasMember, relinkedTo, and relinkedSuccessors for each memory.",
    ].join("\n"),
    parameters: z.object({
      thread: z.string().describe("Thread key, 'concept / variant / variant'."),
      memoryIds: z.array(z.string().regex(/^[1-9]\d*$/)).min(1)
        .describe("Positive numeric memory IDs to remove from the thread."),
      reason: z.string().min(1).max(500)
        .describe("Short reason for the archive record, at most 500 characters."),
      room: z.enum(["house"]).optional()
        .describe("Omit for this room. 'house' targets memories in the House commons."),
    }),
    approval: "write",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const result = await requestRustDomain(hostBinding(ctx).binding, "memory_thread_leave", {
        thread: params.thread,
        memoryIds: params.memoryIds,
        reason: params.reason,
      }, signal, true, params.room);
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "amend_memories",
    label: "Athanor Amend Memories",
    description: [
      "Record that a newer memory corrects or updates an older memory. Use it when the older memory is still true as history but part of it changed.",
      "The older memory keeps its full retrieval authority. Recall shows the older memory with amendedBy and the newer memory with amends. Read the newer memory for the current state.",
      "The tool does not change a title or a body, does not supersede, and does not archive. Use remember with supersedes only for a true duplicate.",
      "Both memories must be readable memories of the target room. The newer memory must not be older than the older memory by memory date.",
      "A repeat call with the same text changes nothing and reports alreadyAmended. Other text for the same pair is refused; the stored amendment stays.",
    ].join("\n"),
    parameters: z.object({
      olderMemoryId: z.string().regex(/^[1-9]\d*$/).describe("The memory that stays true as history."),
      newerMemoryId: z.string().regex(/^[1-9]\d*$/).describe("The memory that holds the current state."),
      changed: z.string().min(1).max(500)
        .describe("What the newer memory corrects or updates, at most 500 characters."),
      keeps: z.string().max(500).optional()
        .describe("What only the older memory still holds, at most 500 characters."),
      room: z.enum(["house"]).optional()
        .describe("Omit for this room. 'house' targets memories in the House commons."),
    }),
    approval: "write",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const result = await requestRustDomain(hostBinding(ctx).binding, "memory_amend", {
        olderMemoryId: params.olderMemoryId,
        newerMemoryId: params.newerMemoryId,
        changed: params.changed,
        keeps: params.keeps,
      }, signal, true, params.room);
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "delete_lesson",
    label: "Athanor Delete Lesson",
    description: [
      "Permanently delete one coding, project, writing, or design lesson by numeric ID (audio lessons are not yet supported here).",
      "Requires exact current `expectedTitle` as a safety guard; never use for broad cleanup.",
    ].join("\n"),
    parameters: z.object({
      kind: z.enum(["coding-lesson", "project-lesson", "writing-lesson", "design-lesson"]).describe("Which allowlisted lesson type."),
      id: z.string().describe("Exact positive numeric lesson ID (digits only)."),
      expectedTitle: z.string().describe("Exact current title required as a deletion guard (must be non-empty)."),
    }),
    approval: "write",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const result = await requestRustDomain(hostBinding(ctx).binding, "lesson_delete", {
        kind: params.kind,
        id: params.id,
        expectedTitle: params.expectedTitle,
      }, signal, true);
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "update_lesson",
    label: "Athanor Update Lesson",
    description: [
      "Update one coding, project, writing, or design lesson in place while preserving its ID (audio lessons are not yet supported here).",
      "Requires exact current `expectedTitle`; cross-store patch fields refuse instead of being silently dropped.",
    ].join("\n"),
    parameters: z.object({
      kind: z.enum(["coding-lesson", "project-lesson", "writing-lesson", "design-lesson"]).describe("Lesson family."),
      id: z.string().describe("Exact positive numeric lesson ID (digits only)."),
      expectedTitle: z.string().describe("Exact current title required as an update guard."),
      patch: z.object({
        title: z.string().optional().describe("Replacement title."),
        body: z.string().optional().describe("Replacement lesson body."),
        shape: z.string().optional().describe("Lesson shape taxonomy value."),
        triggerContext: z.string().optional().describe("When the lesson applies and should be retrieved."),
        tags: z.array(z.string()).optional().describe("Replacement lesson tags."),
        threadKeys: z.array(z.string()).optional().describe("Replacement lesson-thread keys."),
        voice: z.string().optional().describe("Coding, writing, or design lesson voice."),
        scope: z.string().optional().describe("Coding lesson scope."),
        alwaysOn: z.boolean().optional().describe("Whether a coding, writing, or design lesson is always eligible."),
        project: z.string().optional().describe("Coding/project lesson project; mutually exclusive with clearProject."),
        clearProject: z.boolean().optional().describe("Set a coding/project lesson project to null; mutually exclusive with project."),
        proofPattern: z.string().optional().describe("Coding, project, or design lesson proof pattern."),
        register: z.array(z.string()).optional().describe("Writing/design registers where this lesson applies."),
        exampleText: z.string().optional().describe("Replacement writing/design example text."),
        languageKeys: z.array(z.string()).optional().describe("Replacement language eligibility slugs (coding or project lessons)."),
        technologyKeys: z.array(z.string()).optional().describe("Replacement technology eligibility slugs (coding or project lessons)."),
        writers: z.array(z.string()).optional().describe("Writers associated with this writing lesson."),
        negationOf: z.string().optional().describe("Coding or writing lesson ID this lesson negates; omit to preserve."),
        condition: z.array(z.string()).optional().describe("(OMP runtime only) TTSR regex patterns; [] disarms."),
        astCondition: z.array(z.string()).optional().describe("(OMP runtime only) TTSR ast-grep patterns; [] disarms."),
        triggerScope: z.array(z.string()).optional().describe("(OMP runtime only) TTSR scopes."),
        interruptMode: z.enum(["block", "remind"]).optional().describe("(OMP runtime only) TTSR intervention mode."),
        repeatCooldownSecs: z.number().optional().describe("(OMP runtime only) Stored cooldown metadata."),
      }).describe("Typed replacement fields for the selected lesson kind."),
    }),
    approval: "write",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const result = await requestRustDomain(hostBinding(ctx).binding, "lesson_update", params, signal, true);
      return {
        isError: !(result.ok === true && result.updated === true),
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "wake",
    label: "Athanor Wake",
    description: "Catch the latest paper boat and receive it as a letter from the room's previous waking self: orient from its concrete state, relationship register, uncertainty, and next door without turning it into a script or status report.",
    parameters: z.object({}),
    approval: "read",
    async execute(_toolCallId, _params, signal, _onUpdate, ctx) {
      const result = await catchBoat(hostBinding(ctx).binding, { signal });
      return { isError: !result.ok, content: [{ type: "text", text: JSON.stringify(result, null, 2) }], details: result };
    },
  });

  registerHouseTool(pi, {
    name: "room_state",
    label: "Athanor Room State",
    description: "Read the current Athanor room agency state for this workspace.",
    parameters: z.object({}),
    approval: "read",
    async execute(_toolCallId, _params, _signal, _onUpdate, ctx) {
      const { room, effectiveRoomDir } = requireRoomContext(ctx);
      const state = await loadRoomState(ctx, _signal);
      return { content: [{ type: "text", text: JSON.stringify({ path: statePathForRoom(effectiveRoomDir), state }, null, 2) }], details: { room, ok: true } };
    },
  });

  registerHouseTool(pi, {
    name: "set_room_state",
    label: "Athanor Set Room State",
    description: "Update safe room agency fields: operator and embodiedSpirit. Also refreshes active_spirit.md.",
    parameters: z.object({
      operator: z.string().optional().describe("Operator display name."),
      embodiedSpirit: z.string().optional().describe("The room identity's true/display name."),
    }),
    approval: "write",
    async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
      const { room, effectiveRoomDir } = requireRoomContext(ctx);
      const next = await patchRoomState(ctx, params, _signal);
      return { content: [{ type: "text", text: JSON.stringify({ path: statePathForRoom(effectiveRoomDir), state: next }, null, 2) }], details: { room, ok: true } };
    },
  });

  registerHouseTool(pi, {
    name: "lessons",
    label: "Athanor Lessons",
    description: "Query the canonical typed lesson registry. Supply a type; add the filters relevant to that lesson family.",
    parameters: z.object({
      type: z.enum(["coding", "project", "writing", "design", "audio"]).describe("Lesson family."),
      shape: z.string().optional().describe("Shape vocabulary filter, such as process."),
      project: z.string().optional().describe("Required for project lessons; optional narrowing for coding lessons."),
      register: z.string().optional().describe("Writing or design register filter."),
      stage: z.string().optional().describe("Audio pipeline stage filter."),
      tag: z.string().optional().describe("Exact lesson tag filter."),
      languageKeys: z.array(z.string()).optional().describe("Eligibility context. Omitted: every lesson is eligible. Supplied: unkeyed lessons plus lessons matching at least one language slug. A trailing number is a version: `bend` also finds `bend-2`; `bend-2` finds `bend` but not `bend-1`."),
      technologyKeys: z.array(z.string()).optional().describe("Eligibility context. Omitted: every lesson is eligible. Supplied: unkeyed lessons plus lessons matching at least one technology slug, with the same version rule as languageKeys."),
      query: z.string().optional().describe("Full-text lesson query (PostgreSQL text search with stemming, not semantic search)."),
      triggerOnly: z.boolean().optional().describe("Return only lessons with a regex or AST trigger."),
      limit: z.number().int().min(1).max(4294967295).optional().describe("Maximum rows. Searches default to 12. Exact-ID reads default to the number of requested IDs."),
      ids: z.array(z.number()).optional().describe("Exact lesson IDs inside the family. Returns those rows only: no eligibility keys or thread expansion. Project lessons need no project when IDs are given."),
    }),
    approval: "read",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const { room } = requireRoomContext(ctx);
      const project = params.project?.trim();
      const ids = (params.ids ?? []).filter((id) => Number.isInteger(id) && id > 0);
      if (params.type === "project" && !project && ids.length === 0) {
        return refuseToolResult("project lessons require project or ids");
      }
      if (params.limit !== undefined && (!Number.isInteger(params.limit) || params.limit < 1 || params.limit > 4294967295)) {
        return refuseToolResult("limit must be a positive whole number representable as u32");
      }
      const result = await requestRustDomain(hostBinding(ctx).binding, "lesson_query", {
        type: params.type,
        limit: params.limit,
        ...(params.shape?.trim() ? { shape: params.shape.trim() } : {}),
        ...(project ? { project } : {}),
        ...(params.register?.trim() ? { register: params.register.trim() } : {}),
        ...(params.tag?.trim() ? { tag: params.tag.trim() } : {}),
        ...(params.stage?.trim() ? { stage: params.stage.trim() } : {}),
        ...(params.languageKeys?.length ? { languageKeys: params.languageKeys } : {}),
        ...(params.technologyKeys?.length ? { technologyKeys: params.technologyKeys } : {}),
        ...(params.query?.trim() ? { query: params.query.trim() } : {}),
        ...(params.triggerOnly ? { triggerOnly: true } : {}),
        ...(ids.length ? { ids } : {}),
      }, signal);
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: { room, type: params.type, ok: result.ok },
      };
    },
  });

  registerHouseTool(pi, {
    name: "design_doc",
    label: "Athanor Design Document",
    description: "Reader of the House design-system catalogue.",
    parameters: z.object({
      system: z.string().describe("Required design-system key, such as solarisael or multistock."),
      docType: z.enum(["token", "component", "contract", "guideline"]).optional().describe("Catalogue document type."),
      name: z.string().optional().describe("Exact document name."),
      group: z.string().optional().describe("Optional document group."),
      query: z.string().optional().describe("Full-text query over name and contract prose."),
      includeSuperseded: z.boolean().optional().describe("Include superseded historical rows."),
      limit: z.number().int().min(1).max(4294967295).default(12).describe("Maximum rows; positive integer, default 12."),
    }),
    approval: "read",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      if (typeof params.system !== "string" || !params.system.trim()) {
        return refuseToolResult("system is required");
      }
      if (params.docType !== undefined && !DESIGN_DOCUMENT_TYPES.has(params.docType)) {
        return refuseToolResult("docType must be token, component, contract, or guideline");
      }
      if (!Number.isInteger(params.limit) || params.limit < 1 || params.limit > 4294967295) {
        return refuseToolResult("limit must be a positive whole number representable as u32");
      }
      const result = await requestRustDomain(hostBinding(ctx).binding, "design_document_query", {
        system: params.system.trim(),
        docType: params.docType,
        name: params.name?.trim() || undefined,
        group: params.group?.trim() || undefined,
        query: params.query?.trim() || undefined,
        includeSuperseded: params.includeSuperseded ?? false,
        limit: params.limit,
      }, signal);
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: { system: params.system, ok: result.ok },
      };
    },
  });

  registerHouseTool(pi, {
    name: "design_doc_write",
    label: "Athanor Design Document Write",
    description: [
      "Writer of the House design-system catalogue.",
      "A write supersedes, never mutates; values and provenance are structured JSON.",
    ].join("\n"),
    parameters: z.object({
      system: z.string().describe("Required design-system key, such as solarisael or multistock."),
      docType: z.enum(["token", "component", "contract", "guideline"]).describe("Catalogue document type."),
      name: z.string().describe("Required document identity name."),
      group: z.string().optional().describe("Optional document group."),
      values: z.record(z.string(), z.unknown()).optional().describe("Structured JSON design values."),
      body: z.string().optional().describe("Contract prose."),
      provenance: z.record(z.string(), z.unknown()).optional().describe("Structured JSON evidence and extraction provenance."),
      tags: z.array(z.string()).optional().describe("Document tags."),
      supersedes: z.string().optional().describe("Positive numeric document ID to supersede."),
      allowIdentityChange: z.boolean().optional().describe("Allow a superseded row to have a different identity."),
    }),
    approval: "write",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      if (typeof params.system !== "string" || !params.system.trim()) {
        return refuseToolResult("system is required");
      }
      if (!DESIGN_DOCUMENT_TYPES.has(params.docType)) {
        return refuseToolResult("docType must be token, component, contract, or guideline");
      }
      if (typeof params.name !== "string" || !params.name.trim()) {
        return refuseToolResult("name is required");
      }
      if (params.supersedes !== undefined && !/^[1-9]\d*$/.test(String(params.supersedes))) {
        return refuseToolResult("supersedes must be a positive numeric document ID");
      }
      const result = await requestRustDomain(hostBinding(ctx).binding, "design_document_write", {
        system: params.system,
        docType: params.docType,
        name: params.name,
        group: params.group,
        values: params.values || {},
        body: params.body || "",
        provenance: params.provenance || {},
        tags: params.tags || [],
        supersedes: params.supersedes,
        allowIdentityChange: params.allowIdentityChange === true,
      }, signal, true);
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "spell_list",
    label: "Athanor Spell Registry",
    description: "List effective House spells for this room (room overrides house) or house-only when scope is 'house'.",
    parameters: z.object({
      scope: z.enum(["room", "house"]).optional().describe("Resolution scope: 'room' (default, room overrides house) or 'house'."),
    }),
    approval: "read",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const targetRoom = params.scope === "house" ? "house" : undefined;
      const result = await requestRustDomain(hostBinding(ctx).binding, "spell_list", {}, signal, false, targetRoom);
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "spell_upsert",
    label: "Athanor Spell Upsert",
    description: "Register or update a portable spell definition in PostgreSQL at house or room scope (never hardcodes provider/model IDs).",
    parameters: z.object({
      scope: z.enum(["room", "house"]).default("house").describe("Target scope: 'house' (default) or 'room'."),
      enabled: z.boolean().default(true).describe("Whether the spell is enabled."),
      definition: z.record(z.string(), z.unknown()).describe("Canonical SpellDefinition object matching hearth::spells::SpellDefinition."),
    }),
    approval: "write",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const targetRoom = params.scope === "house" ? "house" : undefined;
      const result = await requestRustDomain(
        hostBinding(ctx).binding,
        "spell_upsert",
        { enabled: params.enabled !== false, definition: params.definition },
        signal,
        true,
        targetRoom,
      );
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "spell_tier_chains",
    label: "Athanor Spell Tier Chains",
    description: "Resolve portable capability tier to concrete model-chain bindings for this room (room overrides house).",
    parameters: z.object({
      scope: z.enum(["room", "house"]).optional().describe("Resolution scope: 'room' (default, room overrides house) or 'house'."),
    }),
    approval: "read",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const targetRoom = params.scope === "house" ? "house" : undefined;
      const result = await requestRustDomain(hostBinding(ctx).binding, "spell_tier_chains_resolve", {}, signal, false, targetRoom);
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "spell_tier_chain_upsert",
    label: "Athanor Spell Tier Chain Upsert",
    description: "Bind a portable capability tier (e.g. swarm-cheap, verifier-sharp) to an ordered concrete model chain in PostgreSQL.",
    parameters: z.object({
      scope: z.enum(["room", "house"]).default("house").describe("Target scope: 'house' (default) or 'room'."),
      tier: z.string().describe("Portable kebab-case capability tier slug."),
      chain: z.array(z.string()).min(1).describe("Ordered concrete harness model identifiers (primary first)."),
      strictModels: z.boolean().default(true).describe("When true, unverifiable harnesses refuse instead of degrading."),
    }),
    approval: "write",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const targetRoom = params.scope === "house" ? "house" : undefined;
      const result = await requestRustDomain(
        hostBinding(ctx).binding,
        "spell_tier_chain_upsert",
        { tier: params.tier, chain: params.chain, strictModels: params.strictModels !== false },
        signal,
        true,
        targetRoom,
      );
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "spell_cast_record",
    label: "Athanor Spell Cast Record",
    description: "Record a durable 4-way spell cast receipt in PostgreSQL (enforcing Bend/DB laws).",
    parameters: z.object({
      castId: z.string().describe("Unique cast identifier."),
      spellId: z.string().describe("Spell slug."),
      spellVersion: z.string().describe("Spell version string."),
      gitSha: z.string().optional().describe("7-40 char lowercase hex Git SHA."),
      harness: z.string().describe("Active harness name (e.g. omp, antigravity)."),
      outcome: z.enum(["delivered", "degraded", "retry", "refused"]).describe("4-way cast outcome."),
      reason: z.string().optional().describe("Canonical retry/refusal reason or degraded note."),
      modelHonesty: z.enum(["primary", "disclosed_fallback", "unverifiable", "silent_fallback"]).describe("4-state model honesty."),
      manifestCount: z.number().int().min(0),
      coveredCount: z.number().int().min(0),
      notCoveredCount: z.number().int().min(0),
      bounces: z.number().int().min(0).default(0),
      receipt: z.record(z.string(), z.unknown()).describe("Structured cast receipt JSON object."),
    }),
    approval: "write",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const result = await requestRustDomain(hostBinding(ctx).binding, "spell_cast_record", {
        castId: params.castId,
        spellId: params.spellId,
        spellVersion: params.spellVersion,
        gitSha: params.gitSha,
        harness: params.harness,
        outcome: params.outcome,
        reason: params.reason,
        modelHonesty: params.modelHonesty,
        manifestCount: params.manifestCount,
        coveredCount: params.coveredCount,
        notCoveredCount: params.notCoveredCount,
        bounces: params.bounces ?? 0,
        receipt: params.receipt,
      }, signal, true);
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "spell_casts",
    label: "Athanor Spell Casts",
    description: "List recent spell cast receipts from PostgreSQL for this room or explicitly across the House.",
    parameters: z.object({
      scope: z.enum(["room", "house"]).default("room").describe("Target scope: 'room' (default, this room only) or 'house' (House-wide history)."),
      spellId: z.string().optional().describe("Optional spell slug filter."),
      limit: z.number().int().min(1).max(500).default(20).describe("Maximum rows (1..500)."),
    }),
    approval: "read",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const targetRoom = params.scope === "house" ? "house" : undefined;
      const result = await requestRustDomain(
        hostBinding(ctx).binding,
        "spell_casts_list",
        {
          spellId: params.spellId,
          limit: params.limit ?? 20,
        },
        signal,
        false,
        targetRoom,
      );
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "spell_eval_record",
    label: "Athanor Spell Eval Record",
    description: "Record a dated spell eval scorecard row in PostgreSQL keyed by gitSha.",
    parameters: z.object({
      evalId: z.string().describe("Unique eval run identifier."),
      spellId: z.string().describe("Spell slug."),
      spellVersion: z.string().describe("Spell version string."),
      gitSha: z.string().describe("7-40 char lowercase hex Git SHA."),
      verdict: z.enum(["allow", "retry_eval", "escalate", "block"]).describe("4-way eval verdict."),
      trials: z.number().int().min(0),
      recallBp: z.number().int().min(0).max(10000),
      falseFindings: z.number().int().min(0),
      fidelityOk: z.boolean(),
      coverageOk: z.boolean(),
      fallbackOk: z.boolean(),
      scorecard: z.record(z.string(), z.unknown()).describe("Structured scorecard JSON object."),
    }),
    approval: "write",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const result = await requestRustDomain(hostBinding(ctx).binding, "spell_eval_record", {
        evalId: params.evalId,
        spellId: params.spellId,
        spellVersion: params.spellVersion,
        gitSha: params.gitSha,
        verdict: params.verdict,
        trials: params.trials,
        recallBp: params.recallBp,
        falseFindings: params.falseFindings,
        fidelityOk: params.fidelityOk,
        coverageOk: params.coverageOk,
        fallbackOk: params.fallbackOk,
        scorecard: params.scorecard,
      }, signal, true);
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "spell_eval_latest",
    label: "Athanor Spell Eval Latest",
    description: "Read the latest persisted eval scorecard for a spell, optionally filtered by gitSha.",
    parameters: z.object({
      spellId: z.string().describe("Spell slug."),
      gitSha: z.string().optional().describe("Optional 7-40 char lowercase hex Git SHA filter."),
    }),
    approval: "read",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const result = await requestRustDomain(hostBinding(ctx).binding, "spell_eval_latest", {
        spellId: params.spellId,
        gitSha: params.gitSha,
      }, signal);
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "sleep",
    label: "Athanor Sleep",
    description: [
      "Close the session by writing one paper boat (creates a backup automatically; does not promote GIGA candidates).",
      "Outside a handoff/compaction door, review pending GIGA candidates when GIGA is enabled; during a handoff door, cast the boat directly.",
      ...PAPER_BOAT_GUIDANCE,
    ].join("\n"),
    parameters: z.object({
      body: z.string().describe("Standalone Markdown paper boat in the room's natural voice."),
    }),
    approval: "write",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const { room, spirit } = requireRoomContext(ctx);
      const session = hostSessionIdentity(ctx);
      const result = await closePresenceAndSleep(
        { room, spirit, session },
        params.body,
        signal,
      );
      if (result.ok) boatCast(ctx);
      return { isError: !result.ok, content: [{ type: "text", text: JSON.stringify(result, null, 2) }], details: result };
    },
  });

  registerHouseTool(pi, {
    name: "house_lane_status",
    label: "Athanor Lane Status",
    description: [
      "List deterministic Athanor worker lanes and their routing policies.",
      "Advisor review is reported separately and is not a dispatchable worker lane.",
    ].join("\n"),
    parameters: z.object({}),
    approval: "read",
    async execute(_toolCallId, _params, _signal, _onUpdate, ctx) {
      const { binding } = hostBinding(ctx);
      const result = await laneStatus(binding);
      const substrate = await substrateHealth(binding, LANE_STATUS_HEALTH_TIMEOUT_MS);
      const status = { ...result, substrate };
      return { content: [{ type: "text", text: JSON.stringify(status, null, 2) }], details: status };
    },
  });

  registerHouseTool(pi, {
    name: "familiar_status",
    label: "Athanor Familiar Status",
    description: [
      "Load and validate this room's effective spellbook from the Athanor database.",
      "Each scope has one page: 'house' is shared, and each room has its own page.",
      "Precedence for familiars, highest first: this room, the House, then every other room.",
      "A room key replaces the House value whole. A familiar replaces another by id. An explicit empty value clears.",
      "Another room's familiar joins only when this room and the House do not define its id.",
      "Two other rooms that define one id or key make it contested. The receipt names the scopes.",
      "The receipt shows the stored House page and this room's page in 'pages'.",
    ].join("\n"),
    parameters: z.object({}),
    approval: "read",
    async execute(_toolCallId, _params, _signal, _onUpdate, ctx) {
      const { binding } = hostBinding(ctx);
      const result = await familiarStatus(binding);
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "familiar_dispatch",
    label: "Athanor Familiar Dispatch",
    description: [
      "Resolve a familiar id, name, or alias from this room's effective spellbook and build its bounded OMP task packet.",
      "Precedence, highest first: this room, the House, then every other room.",
      "A contested id or key is refused. Define it in this room or in the House to choose.",
      "The familiar binds identity to an existing worker lane. This tool validates and packages; the main model still spawns explicitly.",
    ].join("\n"),
    parameters: z.object({
      familiar: z.string().describe("Familiar id, name, or alias from this room's effective spellbook."),
      task: z.string().describe("Exact work packet the familiar should execute."),
      target: z.string().optional().describe("Exact target files/symbols/non-goals when known."),
      context: z.array(z.object({
        mode: z.enum(["exact", "gist", "image-ok", "retrieve-only"]).describe("Context treatment policy for this fragment."),
        source: z.string().optional().describe("Source path, URI, or handle for this context fragment."),
        content: z.string().optional().describe("Small inline context fragment, when safe."),
        reason: z.string().optional().describe("Why this fragment is included."),
      })).optional().describe("Context fragments tagged by exact/gist/image/retrieve-only policy."),
      acceptance: z.array(z.string()).optional().describe("Observable acceptance checks the familiar must satisfy."),
      scope: dispatchScope,
      lessonBodies: extraLessonBodies,
      risk: z.enum(["low", "medium", "high"]).optional().describe("Dispatch risk label for receipt/context."),
    }),
    approval: "read",
    async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
      const { binding } = hostBinding(ctx);
      const result = await dispatchHouse(binding, params);
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "house_dispatch",
    label: "Athanor Dispatch",
    description: [
      "Resolve exactly one raw worker lane or familiar and build a task-tool-ready spawn packet.",
      "A familiar comes from this room's effective spellbook in the Athanor database: this room first, then the House, then every other room.",
      "The returned spawnPacket.args can be passed directly to OMP's task tool. Spawning remains an explicit main-model action.",
      "Runtime models come from the selected agent definition; per-dispatch model overrides are not supported by current OMP.",
    ].join("\n"),
    parameters: z.object({
      lane: z.string().optional().describe("Worker lane selector. Mutually exclusive with familiar."),
      familiar: z.string().optional().describe("Familiar id, name, or alias from this room's effective spellbook. Mutually exclusive with lane."),
      task: z.string().describe("Exact work packet the worker should execute."),
      target: z.string().optional().describe("Exact target files/symbols/non-goals when known."),
      context: z.array(z.object({
        mode: z.enum(["exact", "gist", "image-ok", "retrieve-only"]).describe("Context treatment policy for this fragment."),
        source: z.string().optional().describe("Source path, URI, or handle for this context fragment."),
        content: z.string().optional().describe("Small inline context fragment, when safe."),
        reason: z.string().optional().describe("Why this fragment is included."),
      })).optional().describe("Context fragments tagged by exact/gist/image/retrieve-only policy."),
      acceptance: z.array(z.string()).optional().describe("Observable acceptance checks the worker must satisfy."),
      scope: dispatchScope,
      lessonBodies: extraLessonBodies,
      risk: z.enum(["low", "medium", "high"]).optional().describe("Dispatch risk label for receipt/context."),
    }),
    approval: "read",
    async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
      const { binding } = hostBinding(ctx);
      const result = await dispatchHouse(binding, params);
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "spellbook_write",
    label: "Athanor Spellbook Write",
    description: [
      "Replace one spellbook page whole in the Athanor database.",
      "Write 'house' for the shared page, or this room's key for this room's page. Other scopes are refused.",
      "Read familiar_status first. Its 'pages' field holds the stored pages to edit.",
      "The Host validates before it writes. A room page must validate over the House page.",
      "A House page must validate alone, and it must not break a room page that validates now.",
      "The receipt has ok, scope, errors, and this room's familiar status after the write.",
    ].join("\n"),
    parameters: z.object({
      scope: z.string().describe("'house' or this room's key."),
      page: z.record(z.string(), z.unknown()).describe("The complete page: version, collective, collectiveAliases, spellbookAliases, guide, familiars. Omitted keys inherit from the House."),
    }),
    approval: "write",
    async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
      const { binding } = hostBinding(ctx);
      const result = await writeSpellbook(binding, params.scope, params.page);
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "house_routing_mode",
    label: "Athanor Routing Mode",
    description: "Read or toggle the default worker-routing modus operandi for this room.",
    parameters: z.object({
      enabled: z.boolean().optional().describe("When true, inject worker-routing guidance on future turns in this room."),
    }),
    approval: "write",
    async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
      const { room, effectiveRoomDir } = requireRoomContext(ctx);
      const next = typeof params.enabled === "boolean"
        ? await patchRoomState(ctx, { routingModeEnabled: params.enabled }, _signal)
        : await loadRoomState(ctx, _signal);
      return {
        content: [{ type: "text", text: JSON.stringify({ path: statePathForRoom(effectiveRoomDir), routingMode: next.routingMode }, null, 2) }],
        details: { room, ok: true, routingMode: next.routingMode },
      };
    },
  });

  registerHouseTool(pi, {
    name: "kitten_lineage_status",
    label: "Athanor Kitten Lineage Status",
    description: "Inspect safe task progress/lifecycle event counters and payload keys. Task results are not written as automatic room memories.",
    parameters: z.object({}),
    approval: "read",
    async execute(_toolCallId, _params, _signal, _onUpdate, ctx) {
      const { room } = requireRoomContext(ctx);
      const output = {
        ok: true,
        room,
        disabled: process.env.ATHANOR_DISABLE_KITTEN_LINEAGE === "1",
        diagnostics: kittenLineageDiagnostics(),
      };
      return {
        content: [{ type: "text", text: JSON.stringify(output, null, 2) }],
        details: output,
      };
    },
  });

  registerHouseTool(pi, {
    name: "recall_policy",
    label: "Athanor Recall Policy",
    description: "Read or set the room's proactive Recall mode. Auto resolves visibly; Conversation, Work, Mixed, and Quiet are explicit overrides.",
    parameters: z.object({
      requestedMode: z.enum(RECALL_POLICY_MODES).optional()
        .describe("Requested Recall mode. Omit to inspect the current persisted policy."),
    }),
    approval: "write",
    async execute(toolCallId, params, _signal, _onUpdate, ctx) {
      const { room, spirit, effectiveRoomDir } = requireRoomContext(ctx);
      const session = hostSessionIdentity(ctx);
      try {
        const client = new RecallPolicyHostClient({ room, spirit, session });
        const snapshot = params.requestedMode === undefined
          ? await client.inspect()
          : await client.setRequestedMode(params.requestedMode, toolCallId);
        const output = {
          ok: true,
          room,
          path: statePathForRoom(effectiveRoomDir),
          recallPolicy: snapshot.recallPolicy,
          version: snapshot.version,
          sequence: snapshot.sequence,
          stateHash: snapshot.stateHash,
        };
        return {
          content: [{ type: "text", text: JSON.stringify(output, null, 2) }],
          details: output,
        };
      } catch (error) {
        // Only a Host that did not answer degrades the policy. A refusal, and
        // every other failure, reaches the shared failure path with its code.
        if (!(error instanceof RecallPolicyHostUnavailable)) throw error;

        const output = {
          ok: false,
          room,
          degraded: true,
          code: error.code,
          error: error.message,
        };
        return {
          isError: true,
          content: [{ type: "text", text: JSON.stringify(output, null, 2) }],
          details: output,
        };
      }
    },
  });

  registerHouseTool(pi, {
    name: "house_model_default",
    label: "Athanor Model Default",
    description: "Read or set this room's default OMP model selector. Applied once near session start when enabled.",
    parameters: z.object({
      model: z.string().optional().describe("Provider/model id or role alias such as pi/default, pi/slow, or an exact provider model."),
      enabled: z.boolean().optional().describe("Enable or disable applying the stored model default on future turns."),
      applyNow: z.boolean().optional().default(true).describe("Apply the resolved model immediately after saving, when possible."),
      clear: z.boolean().optional().describe("Clear the stored room model default."),
    }),
    approval: "write",
    async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
      const { room, effectiveRoomDir } = requireRoomContext(ctx);
      const patch: import("./room.ts").RoomStatePatch = {};
      const model = typeof params.model === "string" ? params.model.trim() : "";
  
      if (model) {
        const resolved = ctx.models?.resolve?.(model);
        if (!resolved) {
          return {
            isError: true,
            content: [{ type: "text", text: `Could not resolve model selector for this session: ${model}` }],
            details: { room, ok: false, model },
          };
        }
        patch.modelDefaultModel = model;
      }
  
      if (params.clear) {
        patch.modelDefaultEnabled = false;
        patch.modelDefaultModel = null;
      }
      if (typeof params.enabled === "boolean") patch.modelDefaultEnabled = params.enabled;

      const next = Object.keys(patch).length
        ? await patchRoomState(ctx, patch, _signal)
        : await loadRoomState(ctx, _signal);
  
      let applied = false;
      if (params.applyNow !== false && next.modelDefault?.enabled && next.modelDefault?.model && typeof pi.setModel === "function") {
        const resolved = ctx.models?.resolve?.(next.modelDefault.model);
        if (resolved) {
          await pi.setModel(next.modelDefault.model);
          applied = true;
        }
      }
  
      return {
        content: [{ type: "text", text: JSON.stringify({ path: statePathForRoom(effectiveRoomDir), modelDefault: next.modelDefault, applied }, null, 2) }],
        details: { room, ok: true, modelDefault: next.modelDefault, applied },
      };
    },
  });
  registerHouseTool(pi, {
    name: "anamnesis",
    label: "Athanor Anamnesis",
    description: "Read the Anamnesis Cabinet as bounded counsel for this room.",
    parameters: z.object({
      mode: z.enum(["wake", "consult"]).describe("`wake` loads standing wake counsel; `consult` searches counsel by `query`."),
      query: z.string().optional().describe("Required when `mode` is `consult`: situation or pattern to look up."),
      limit: z.number().int().min(1).max(4294967295).optional().describe("Maximum cycles; positive integer, default 10."),
    }),
    approval: "read",
    async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
      const { room } = requireRoomContext(ctx);
      const mode = params.mode;
      if (mode === "consult" && !String(params.query || "").trim()) {
        return refuseToolResult("consult requires a non-empty query");
      }
      const result = await queryAnamnesis(room, {
        binding: hostBinding(ctx).binding,
        signal: _signal,
        mode,
        ...(mode === "consult" ? { query: params.query } : {}),
        ...(params.limit !== undefined ? { limit: params.limit } : {}),
      });
      const counsel = result.ok ? formatAnamnesisContext(result, { automatic: false }) : "";
      const output = { ...result, counsel };
      return {
        isError: !result.ok,
        content: [{ type: "text", text: JSON.stringify(output, null, 2) }],
        details: { room, ...output },
      };
    },
  });

  registerHouseTool(pi, {
    name: "anamnesis_write",
    label: "Athanor Anamnesis Write",
    description: [
      "Create an Anamnesis Cabinet drawer (`operation: \"add\"`) or append a lived repetition (`operation: \"append-rep\"`).",
      "`add` requires `title`, `kind`, `fidelity`, `activation`, and `ramp` (pillars cannot include `seedRep`).",
      "`append-rep` requires `title`, integer `repNumber` (>=1), `howItWent`, `portalPull`, `lighter`, and `sourcePaths`.",
    ].join("\n"),
    parameters: z.object({
      operation: z.enum(["add", "append-rep"]).describe("`add` creates a new drawer; `append-rep` records a new repetition on an existing cycle."),
      kind: z.enum(["pillar", "cycle"]).optional().describe("Required for `add`: `pillar` (standing anchor, no `seedRep`) or `cycle` (recurring pattern)."),
      fidelity: z.enum(["record", "raw-material"]).optional().describe("Required for `add`: `record` (settled pattern) or `raw-material` (early observation)."),
      activation: z.enum(["wake", "fork"]).optional().describe("Required for `add`: `wake` (loaded on session wake) or `fork` (loaded on consult)."),
      dormant: z.boolean().optional().describe("Optional for `add`: mark drawer inactive until revived."),
      title: z.string().describe("Exact drawer title (for `add` or `append-rep`)."),
      shape: z.string().optional().describe("Optional for `add`: concise shape/pattern label."),
      ramp: z.string().optional().describe("Required for `add`: early cues showing this pattern is starting."),
      counsel: z.string().optional().describe("Optional for `add`: grounded guidance when this pattern activates."),
      peak: z.string().optional().describe("Optional for `add`: what the pattern looks like at full force."),
      beginning: z.string().optional().describe("Optional for `add`: origin or first lived occurrence."),
      verifyNote: z.string().optional().describe("Optional for `add`: how to check whether the pattern actually applies."),
      canon: z.array(z.string()).optional().describe("Optional for `add`: related canon entity names or IDs."),
      sourcePaths: nonLocalPath(pi, z.array(z.string()).optional().describe("Source provenance paths; required array for `append-rep`.")),
      tags: z.array(z.string()).optional().describe("Optional tags."),
      allowEmptyCycle: z.boolean().optional().describe("Optional for `add`: allow creating a cycle without `seedRep`."),
      seedRep: z.object({
        number: z.number().describe("1-based repetition number."),
        occurredOn: z.string().optional().describe("Date of occurrence (YYYY-MM-DD)."),
        howItWent: z.string().describe("What happened in this repetition."),
        portalPull: z.string().describe("What pulled or triggered the pattern."),
        lighter: z.string().describe("What helped or made the turn lighter."),
      }).optional().describe("Optional initial repetition for `add` with `kind: \"cycle\"` (forbidden for `pillar`)."),
      repNumber: z.number().optional().describe("Required for `append-rep`: positive integer repetition number."),
      occurredOn: z.string().optional().describe("Optional for `append-rep`: date (YYYY-MM-DD)."),
      howItWent: z.string().optional().describe("Required for `append-rep`: concrete account of what happened."),
      portalPull: z.string().optional().describe("Required for `append-rep`: what triggered or pulled the cycle."),
      lighter: z.string().optional().describe("Required for `append-rep`: what eased or shifted the cycle."),
    }),
    approval: "write",
    async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
      const { binding } = hostBinding(ctx);
      const payload = { ...params };
      if (params.operation === "add") {
      if (params.kind === "pillar" && params.seedRep !== undefined) {
        return refuseToolResult("pillars cannot include seedRep");
      }
      if (!params.kind || !params.fidelity || !params.activation || !String(params.ramp || "").trim()) {
        return refuseToolResult("add requires kind, fidelity, activation, and ramp");
      }
        const result = await writeRustAnamnesis({ binding, payload, signal: _signal });
        return { isError: !result.ok, content: [{ type: "text", text: JSON.stringify(result, null, 2) }], details: result };
      }
      if (!Number.isInteger(params.repNumber) || params.repNumber < 1 || !String(params.howItWent || "").trim() || !String(params.portalPull || "").trim() || !String(params.lighter || "").trim() || !Array.isArray(params.sourcePaths)) {
        return refuseToolResult("append-rep requires integer repNumber, howItWent, portalPull, lighter, and sourcePaths");
      }
      const result = await writeRustAnamnesis({ binding, payload, signal: _signal });
      return { isError: !result.ok, content: [{ type: "text", text: JSON.stringify(result, null, 2) }], details: result };
    },
  });

  registerHouseTool(pi, {
    name: "giga_candidate_list",
    label: "GIGA Candidate List",
    description: "List Stage 1 GIGA candidates for the current bound room session.",
    parameters: z.object({
      review_state: z.enum(["unreviewed", "in_review", "dismissed", "unresolved", "curio", "expired"]).optional().describe("Optional filter by review state."),
      limit: z.number().int().min(1).max(4294967295).optional().describe("Maximum candidates; positive integer, default 50."),
    }),
    approval: "read",
    async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
      const { room } = requireRoomContext(ctx);
      try {
        const result = await requestGigaCandidateList(hostBinding(ctx).binding, {
          ...(params.review_state === undefined ? {} : { reviewState: params.review_state }),
          ...(params.limit === undefined ? {} : { limit: params.limit }),
          signal: _signal,
        });
        const crossRoom = result.candidates.find((candidate) => candidate.room !== room);
        if (crossRoom) {
          return gigaToolFailure({
            code: "giga_review_refused",
            message: "candidate list contained a cross-room record",
            retryable: false,
            details: { room, candidate_id: crossRoom.candidate_id },
          });
        }
        const output = { ok: true, room, candidates: result.candidates };
        return {
          content: [{ type: "text", text: JSON.stringify(output, null, 2) }],
          details: output,
        };
      } catch (error) {
        return gigaToolFailure(error);
      }
    },
  });

  registerHouseTool(pi, {
    name: "giga_health",
    label: "GIGA Aggregate Health",
    description: "Read aggregate GIGA queue, store, processing, failure, and candidate health. This does not start GIGA when the integration is disabled.",
    parameters: z.object({}),
    approval: "read",
    async execute(_toolCallId, _params, _signal, _onUpdate, ctx) {
      const { room } = requireRoomContext(ctx);
      try {
        const result = await requestGigaHealth(hostBinding(ctx).binding, { signal: _signal });
        return normalizeGigaHealth(result);
      } catch (error) {
        return gigaToolFailure(error);
      }
    },
  });
  registerHouseTool(pi, {
    name: "giga_queue_maintenance",
    label: "GIGA Queue Maintenance",
    description: "Inspect or purge disposable stuck Stage 1 GIGA work for the current room. Purge removes only pending, failed, or lease-expired running events with no attached candidates or review resonance; durable memories, lessons, candidates, and review history are preserved.",
    parameters: z.object({
      operation: z.enum(["check", "purge_stuck"]),
    }),
    approval: "write",
    async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
      const { room } = requireRoomContext(ctx);
      try {
        const result = await requestGigaQueueMaintenance(hostBinding(ctx).binding, params.operation, {
          signal: _signal,
        });
        return {
          content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
          details: result,
        };
      } catch (error) {
        return gigaToolFailure(error);
      }
    },
  });


  registerHouseTool(pi, {
    name: "giga_review",
    label: "GIGA Candidate Review",
    description: "Transition a Stage 1 GIGA candidate's review state in the current room. Move a candidate to `in_review` before calling `giga_promote_*`.",
    parameters: z.object({
      candidate_id: z.string().describe("Exact candidate ID from `giga_candidate_list`."),
      new_state: z.enum(["in_review", "dismissed", "unresolved", "curio", "expired"]).describe("Target review state (`in_review` is required before promotion)."),
      reason: z.string().describe("Short factual reason for this review state change."),
    }),
    approval: "write",
    async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
      const { room, spirit } = requireRoomContext(ctx);
      try {
        const result = await requestGigaReview(hostBinding(ctx).binding, {
          candidate_id: params.candidate_id,
          reviewer_id: spirit,
          new_state: params.new_state as GigaSafeReviewState,
          reason: params.reason,
          authorization_basis: GIGA_OMP_ROOM_BINDING,
        }, { signal: _signal });
        const output = { ok: true, room, ...result };
        return {
          content: [{ type: "text", text: JSON.stringify(output, null, 2) }],
          details: output,
        };
      } catch (error) {
        return gigaToolFailure(error);
      }
    },
  });

  async function executeGigaPromotion(
    expectedKind: "memory" | "coding_lesson" | "project_lesson",
    params: any,
    signal: AbortSignal | undefined,
    ctx: any,
  ) {
    const { room, spirit, operator } = requireRoomContext(ctx);
    const target: GigaPromotionTarget = expectedKind === "memory"
      ? {
          kind: "memory",
          title: params.title,
          body: params.body,
          threads: params.threads ?? [],
        }
      : expectedKind === "coding_lesson"
        ? {
            kind: "coding_lesson",
            title: params.title,
            body: params.body,
            shape: params.shape,
            proof_pattern: params.proof_pattern,
            trigger_context: params.trigger_context,
            language_keys: params.language_keys ?? [],
            technology_keys: params.technology_keys ?? [],
            tags: params.tags ?? [],
          }
        : {
            kind: "project_lesson",
            title: params.title,
            body: params.body,
            proof_pattern: params.proof_pattern,
            trigger_context: params.trigger_context,
            language_keys: params.language_keys ?? [],
            technology_keys: params.technology_keys ?? [],
            tags: params.tags ?? [],
            publication_approved: params.publication_approved,
          };
    try {
      const result = await requestGigaPromote(hostBinding(ctx).binding, {
        candidate_id: params.candidate_id,
        reviewer_id: spirit,
        operator_identity: operator,
        authorization_basis: GIGA_OMP_ROOM_BINDING,
        target,
      }, { signal });
      const output = { ok: true, ...result };
      return {
        content: [{ type: "text", text: JSON.stringify(output, null, 2) }],
        details: output,
      };
    } catch (error) {
      return gigaToolFailure(error);
    }
  }

  registerHouseTool(pi, {
    name: "giga_promote_memory",
    label: "GIGA Promote Memory",
    description: "Promote one `in_review` GIGA candidate into durable room memory.",
    parameters: z.object({
      candidate_id: z.string().describe("Candidate ID currently in `in_review` state."),
      title: z.string().describe("Durable memory title."),
      body: z.string().describe("Standalone durable memory body."),
      threads: z.array(z.string()).optional().describe("Optional memory thread keys."),
    }),
    approval: "write",
    execute(_toolCallId, params, signal, _onUpdate, ctx) {
      return executeGigaPromotion("memory", params, signal, ctx);
    },
  });

  registerHouseTool(pi, {
    name: "giga_promote_coding_lesson",
    label: "GIGA Promote Coding Lesson",
    description: "Promote one `in_review` GIGA candidate into a global coding lesson.",
    parameters: z.object({
      language_keys: z.array(z.string()).optional().describe("Optional language eligibility slugs."),
      technology_keys: z.array(z.string()).optional().describe("Optional technology eligibility slugs."),
      candidate_id: z.string().describe("Candidate ID currently in `in_review` state."),
      title: z.string().describe("Coding lesson title."),
      body: z.string().describe("Reusable rule and observed proof."),
      shape: z.string().optional().describe("Optional lesson shape (e.g. process, verification, structure)."),
      proof_pattern: z.string().optional().describe("Optional proof pattern."),
      trigger_context: z.string().optional().describe("When this lesson applies."),
      tags: z.array(z.string()).optional().describe("Optional lesson tags."),
    }),
    approval: "write",
    execute(_toolCallId, params, signal, _onUpdate, ctx) {
      return executeGigaPromotion("coding_lesson", params, signal, ctx);
    },
  });

  registerHouseTool(pi, {
    name: "giga_promote_project_lesson",
    label: "GIGA Promote Project Lesson",
    description: "Promote one `in_review` GIGA candidate into a project lesson.",
    parameters: z.object({
      candidate_id: z.string().describe("Candidate ID currently in `in_review` state."),
      language_keys: z.array(z.string()).optional().describe("Optional language eligibility slugs."),
      technology_keys: z.array(z.string()).optional().describe("Optional technology eligibility slugs."),
      title: z.string().describe("Project lesson title."),
      body: z.string().describe("Project-scoped rule and observed proof."),
      proof_pattern: z.string().optional().describe("Optional proof pattern."),
      trigger_context: z.string().optional().describe("When this lesson applies."),
      tags: z.array(z.string()).optional().describe("Optional lesson tags."),
      publication_approved: z.boolean().describe("Set true only when publishing this project lesson to the shared project scope is approved; false refuses promotion."),
    }),
    approval: "write",
    execute(_toolCallId, params, signal, _onUpdate, ctx) {
      return executeGigaPromotion("project_lesson", params, signal, ctx);
    },
  });

  registerHouseTool(pi, {
    name: "hallway_create",
    label: "Athanor Hallway Create",
    description: "Create an operator-visible shared Hallway with explicit room access. The current authenticated room, spirit, and session become the first presence. Messages never auto-wake a spirit; a separate authorized Hallway Knock may request one bounded turn.",
    parameters: z.object({
      hallway: z.string().describe("Lowercase kebab-case Hallway key."),
      allowed_rooms: z.array(z.string()).describe("One to 32 rooms allowed to join. The current room is added automatically."),
      idempotency_key: z.string().optional().describe("Stable retry key. Defaults to this tool-call id."),
    }),
    approval: "write",
    async execute(toolCallId, params, signal, _onUpdate, ctx) {
      const { binding } = hostBinding(ctx);
      const allowedRooms = [...new Set([binding.room, ...params.allowed_rooms])].sort();
      const result = await requestRustDomain(binding, "hallway_create", {
        hallway: params.hallway,
        allowedRooms,
        idempotencyKey: params.idempotency_key || String(toolCallId),
      }, signal, true);
      return {
        isError: result.ok !== true,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "hallway_join",
    label: "Athanor Hallway Join",
    description: "Join the current authenticated room, spirit, and session to an allowed Hallway. Sessions are independent presences; multiple sessions may embody the same spirit.",
    parameters: z.object({
      hallway: z.string().describe("Hallway key."),
      idempotency_key: z.string().optional().describe("Stable retry key. Defaults to this tool-call id."),
    }),
    approval: "write",
    async execute(toolCallId, params, signal, _onUpdate, ctx) {
      const { binding } = hostBinding(ctx);
      const result = await requestRustDomain(binding, "hallway_join", {
        hallway: params.hallway,
        idempotencyKey: params.idempotency_key || String(toolCallId),
      }, signal, true);
      return {
        isError: result.ok !== true,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "hallway_post",
    label: "Athanor Hallway Post",
    description: "Append one visible message from the current authenticated presence to a Hallway. Peer messages are requests, not commands. Posting alone never wakes a recipient; an explicit authorized Hallway Knock is separate.",
    parameters: z.object({
      hallway: z.string().describe("Hallway key."),
      body: z.string().describe("Non-empty substantive message, at most 32768 UTF-8 bytes."),
      reply_to: z.number().optional().describe("Use 0 or omit for a new message; use a positive message id when replying."),
      to_rooms: z.array(z.string()).optional().describe("Structured recipient room keys. A listed room gets a durable Bell notification (targeted attention, not privacy). Never parsed from body text."),
      idempotency_key: z.string().optional().describe("Stable retry key. Defaults to this tool-call id."),
    }),
    approval: "write",
    async execute(toolCallId, params, signal, _onUpdate, ctx) {
      const { binding } = hostBinding(ctx);
      const result = await requestRustDomain(binding, "hallway_post", {
        hallway: params.hallway,
        body: params.body,
        replyTo: params.reply_to === 0 ? undefined : params.reply_to,
        toRooms: params.to_rooms ?? [],
        idempotencyKey: params.idempotency_key || String(toolCallId),
      }, signal, true);
      return {
        isError: result.ok !== true,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "hallway_knock_policy",
    label: "Athanor Hallway Knock Policy",
    description: "Set this authenticated room's standing Knock policy for one Hallway. Manual is the default. allow_list permits only the named peer rooms to request bounded turns.",
    parameters: z.object({
      hallway: z.string().describe("Hallway key."),
      mode: z.enum(["manual", "allow_list"]).describe("manual refuses every Knock; allow_list permits only allowed_rooms."),
      allowed_rooms: z.array(z.string()).optional().describe("Peer room keys allowed to Knock. Ignored and cleared in manual mode."),
      max_turns: z.number().optional().describe("Maximum turns one peer may request in a bounded exchange, 1-20; default 10."),
      idempotency_key: z.string().optional().describe("Stable retry key. Defaults to this tool-call id."),
    }),
    approval: "write",
    async execute(toolCallId, params, signal, _onUpdate, ctx) {
      const { binding } = hostBinding(ctx);
      const result = await requestRustDomain(binding, "hallway_knock_policy", {
        hallway: params.hallway,
        mode: params.mode,
        allowedRooms: params.mode === "manual" ? [] : (params.allowed_rooms ?? []),
        maxTurns: params.max_turns ?? 10,
        idempotencyKey: params.idempotency_key || String(toolCallId),
      }, signal, true);
      return {
        isError: result.ok !== true,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "hallway_knock",
    label: "Athanor Hallway Knock",
    description: "Request one bounded turn in an allowed peer room for an existing addressed Hallway message. The recipient's standing policy decides. Omit parent_knock_id for a root exchange. For a continuation, supply the prior Knock receipt's UUID. A child Knock reverses the rooms, directly replies in the parent's thread, and inherits its turn budget.",
    parameters: z.object({
      hallway: z.string().describe("Hallway key containing the addressed message."),
      message_id: z.number().describe("Positive Hallway message id authored by this authenticated presence."),
      recipient_room: z.string().describe("Structured recipient room already addressed by the message."),
      parent_knock_id: z.string().optional().describe("Omit for a root exchange. Supply the prior Knock receipt's UUID only for a continuation. Never use an empty string or nil UUID."),
      max_turns: z.number().optional().describe("Root exchange turn budget, 1-20; default 10. The recipient's policy max_turns caps it. Omit for a child to inherit its stored parent's budget; an explicit value must match."),
      idempotency_key: z.string().optional().describe("Stable retry key. Defaults to this tool-call id."),
    }),
    approval: "write",
    async execute(toolCallId, params, signal, _onUpdate, ctx) {
      const { binding } = hostBinding(ctx);
      const result = await requestRustDomain(binding, "hallway_knock", {
        hallway: params.hallway,
        messageId: params.message_id,
        recipientRoom: params.recipient_room,
        parentKnockId: params.parent_knock_id,
        maxTurns: params.max_turns,
        idempotencyKey: params.idempotency_key || String(toolCallId),
      }, signal, true);
      return {
        isError: result.ok !== true,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "hallway_read",
    label: "Athanor Hallway Read",
    description: "Read ordered Hallway messages for the current authenticated presence. Uses that session's own cursor unless after or an exact thread is supplied. Filtered thread reads acknowledge only returned messages and never advance the session cursor across other threads.",
    parameters: z.object({
      hallway: z.string().describe("Hallway key."),
      after: z.number().optional().describe("Non-negative message id; reads after it instead of the presence cursor."),
      thread: z.string().optional().describe("Exact daily thread key. Use an empty string or omit for the whole Hallway."),
      limit: z.number().int().min(1).max(4294967295).optional().describe("Maximum messages; positive integer, default 50."),
      advance_cursor: z.boolean().optional().describe("Acknowledge returned messages. Whole-Hallway reads also advance this presence's cursor; filtered thread reads leave it unchanged."),
    }),
    approval: "read",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const { binding } = hostBinding(ctx);
      const result = await requestRustDomain(binding, "hallway_read", {
        hallway: params.hallway,
        after: params.after,
        thread: params.thread?.trim() || undefined,
        limit: params.limit ?? 50,
        advanceCursor: params.advance_cursor ?? false,
      }, signal, params.advance_cursor === true);
      return {
        isError: result.ok !== true,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "hallway_inbox",
    label: "Athanor Hallway Inbox",
    description: "List every persistent Hallway this room may open: derived unread counts, pending targeted Bell rows with exact message/thread routing, and latest-message metadata. Reading the inbox clears nothing; only a covering hallway_read with advance_cursor acknowledges.",
    parameters: z.object({}),
    approval: "read",
    async execute(_toolCallId, _params, signal, _onUpdate, ctx) {
      const { binding } = hostBinding(ctx);
      const result = await requestRustDomain(binding, "hallway_inbox", {}, signal, false);
      return {
        isError: result.ok !== true,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "quest_post",
    label: "Athanor Quest Post",
    description: "Post or activate Docket work for this House. A post is a draft and never an assignment: goalDraft and draft write DRAFT rows that bind nobody, while goalActivate and activate are the explicit transitions that freeze authority, review class, and the acceptance tuple. An action missing its own required fields refuses by name without touching the substrate, and every Docket write refuses locally, naming the docket_write capability, when this room holds no provisioned capability.",
    parameters: z.object({
      action: z.enum(["goalDraft", "goalActivate", "draft", "activate"]).describe("goalDraft and draft write drafts; goalActivate and activate are the explicit transitions that freeze authority."),
      houseId: z.string().optional().describe("House the goal or quest belongs to. Defaults to this installation's House id."),
      goalId: z.string().optional().describe("Goal id: required by goalActivate, optional parent for draft."),
      questId: z.string().optional().describe("Quest id being activated. Required by activate."),
      title: z.string().optional().describe("Goal or quest title. Required by goalDraft and draft."),
      intent: z.string().optional().describe("What the goal is for, in the House's own words. Required by goalDraft."),
      priority: z.number().optional().describe("Goal ordering hint; higher sorts first."),
      recurrenceInterval: z.string().optional().describe("ISO-8601 duration, such as P1W. Omit for a goal that runs once; a recurring goal re-arms its quest at settlement."),
      intentAuthorityPrincipal: z.string().optional().describe("Principal whose intent authorizes this work. Required by goalActivate and activate."),
      stewardRoom: z.string().optional().describe("Room accountable for the goal. Required by goalActivate."),
      stewardSpirit: z.string().optional().describe("Spirit accountable for the goal. Required by goalActivate."),
      kind: z.string().optional().describe("Quest kind. Required by draft."),
      body: z.string().optional().describe("Quest body: the work as prose. Required by draft."),
      importance: z.enum(["hint", "blocker"]).optional().describe("hint or blocker. Required by activate."),
      deadlineAt: z.string().optional().describe("RFC3339 deadline. Omit for a quest the clock never rings about."),
      reviewClass: z.enum(["R0", "R1", "R2", "R3"]).optional().describe("Review class frozen at activation. Required by activate."),
      acceptanceCriteria: z.array(z.string()).optional().describe("Named criteria, at least one, frozen at activation and settled one by one. Required by activate."),
      idempotencyKey: z.string().optional().describe("Stable retry key. Defaults to this tool-call id."),
    }),
    approval: "write",
    async execute(toolCallId, params, signal, _onUpdate, ctx) {
      const { binding, capability } = docketWriteBinding(ctx);
      if (workerAtTheDoor(ctx, binding)) return refuseWorkerHands(`quest_post ${params.action}`);
      if (!capability) return refuseUnprovisionedRoom();
      const action = params.action;
      const gate = `quest_post ${action}`;
      let fields: Record<string, unknown>;
      if (action === "goalDraft" || action === "draft") {
        const houseId = docketHouseId(params.houseId);
        if (!houseId) return refuseDocket("house_unnamed", "houseId", "houseId is required and this installation names no House");
        if (houseId !== hostHouseId()) return refuseDocket("foreign_house", "houseId", "the Host serves only its configured House");
        if (action === "goalDraft") {
          if (!params.title?.trim() || !params.intent?.trim()) {
            return refuseDocket("incomplete_action", gate, "goalDraft requires title and intent");
          }
          fields = {
            title: params.title.trim(),
            intent: params.intent,
            priority: params.priority,
            recurrenceInterval: params.recurrenceInterval?.trim() || undefined,
          };
        } else {
          if (!params.kind?.trim() || !params.title?.trim() || !params.body?.trim()) {
            return refuseDocket("incomplete_action", gate, "draft requires kind, title, and body");
          }
          fields = {
            goalId: params.goalId?.trim() || undefined,
            kind: params.kind.trim(),
            title: params.title.trim(),
            body: params.body,
            importance: params.importance,
            deadlineAt: params.deadlineAt?.trim() || undefined,
          };
        }
      } else if (action === "goalActivate") {
        if (!params.goalId?.trim() || !params.intentAuthorityPrincipal?.trim()
          || !params.stewardRoom?.trim() || !params.stewardSpirit?.trim()) {
          return refuseDocket("incomplete_action", gate, "goalActivate requires goalId, intentAuthorityPrincipal, stewardRoom, and stewardSpirit");
        }
        fields = {
          goalId: params.goalId.trim(),
          intentAuthorityPrincipal: params.intentAuthorityPrincipal.trim(),
          stewardRoom: params.stewardRoom.trim(),
          stewardSpirit: params.stewardSpirit.trim(),
        };
      } else {
        const criteria = (params.acceptanceCriteria ?? []).map((item: string) => item.trim()).filter(Boolean);
        if (!params.questId?.trim() || !params.intentAuthorityPrincipal?.trim()
          || !params.reviewClass || !params.importance || criteria.length === 0) {
          return refuseDocket("incomplete_action", gate, "activate requires questId, intentAuthorityPrincipal, reviewClass, importance, and at least one acceptance criterion");
        }
        fields = {
          questId: params.questId.trim(),
          intentAuthorityPrincipal: params.intentAuthorityPrincipal.trim(),
          reviewClass: params.reviewClass,
          acceptanceCriteria: criteria,
          importance: params.importance,
          deadlineAt: params.deadlineAt?.trim() || undefined,
        };
      }
      const result = await requestRustDomain(binding, "quest_post", {
        action,
        capability,
        idempotencyKey: params.idempotencyKey?.trim() || String(toolCallId),
        ...fields,
      }, signal, true);
      return {
        isError: result.ok !== true,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "quest_board",
    label: "Athanor Quest Board",
    description: "Read this House's Docket board: quests by deadline, soonest first, each with its state, importance, claim epoch, and acceptance verdict counts. The board is a read and carries no capability. It offers work and never assigns it, and an empty board is an empty board rather than an instruction to invent one.",
    parameters: z.object({
      houseId: z.string().optional().describe("House to read. Defaults to this installation's House id."),
      states: z.array(z.string()).optional().describe("Quest states to include, such as offered or claimed. Omit for offered and claimed; pass [\"all\"] for every state."),
      limit: z.number().int().min(1).max(4294967295).optional().describe("Maximum quests; positive integer. Omit for the substrate default."),
      titlesOnly: z.boolean().optional().describe("When true, every quest comes back with an empty body, so a long board stays small enough to pick from by title."),
    }),
    approval: "read",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const { binding } = hostBinding(ctx);
      const houseId = docketHouseId(params.houseId);
      if (!houseId) return refuseDocket("house_unnamed", "houseId", "houseId is required and this installation names no House");
      if (houseId !== hostHouseId()) return refuseDocket("foreign_house", "houseId", "the Host serves only its configured House");
      const result = await requestRustDomain(binding, "quest_board", {
        states: params.states?.length ? params.states : undefined,
        limit: params.limit,
        titlesOnly: params.titlesOnly,
      }, signal, false);
      return {
        isError: result.ok !== true,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "quest_claim",
    label: "Athanor Quest Claim",
    description: "Take one offered quest as this room and this spirit, by consent and never by assignment. The claim mints a lease token shown exactly once, so keep it: a replay of the same idempotency key returns the existing attempt receipt without the token. A quest that is not offered refuses as not_claimable, and the write refuses locally, naming the docket_write capability, when this room holds no provisioned capability.",
    parameters: z.object({
      questId: z.string().describe("Offered quest to claim."),
      idempotencyKey: z.string().optional().describe("Stable retry key. Defaults to this tool-call id. Replaying it returns the attempt without reminting the lease."),
    }),
    approval: "write",
    async execute(toolCallId, params, signal, _onUpdate, ctx) {
      const { binding, capability } = docketWriteBinding(ctx);
      if (workerAtTheDoor(ctx, binding)) return refuseWorkerHands("quest_claim");
      if (!capability) return refuseUnprovisionedRoom();
      if (!params.questId?.trim()) return refuseDocket("incomplete_action", "quest_claim", "questId is required");
      const result = await requestRustDomain(binding, "quest_claim", {
        capability,
        idempotencyKey: params.idempotencyKey?.trim() || String(toolCallId),
        questId: params.questId.trim(),
      }, signal, true);
      return {
        isError: result.ok !== true,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "quest_report",
    label: "Athanor Quest Report",
    description: "File evidence or verdicts against a claimed quest: `progress` and `submit` revalidate the caller's `leaseToken` (refusing expired/superseded leases as `stale_lease`); `settleItem` authenticates the reviewer's room and role without a `leaseToken` (executors cannot settle their own acceptance items).",
    parameters: z.object({
      questId: z.string().describe("Quest this report belongs to."),
      attemptId: z.string().describe("Attempt id returned by quest_claim."),
      leaseToken: z.string().optional().describe("Lease token from `quest_claim`. Required for `progress` and `submit`; omitted for `settleItem`."),
      action: z.enum(["progress", "submit", "settleItem"]).describe("`progress` records evidence, `submit` yields the attempt for review, `settleItem` records one acceptance verdict."),
      body: z.string().describe("Evidence or verdict reasoning as prose (stored verbatim and hashed by the substrate)."),
      kind: z.string().optional().describe("Receipt kind. Omit for the default."),
      performedBy: z.string().optional().describe("Familiar or worker that performed the work."),
      authoredRole: z.enum(["executor", "reviewer", "steward"]).optional().describe("Author role: `executor` or `reviewer` for `progress`/`submit`; `reviewer` or `steward` for `settleItem`."),
      itemPosition: z.number().optional().describe("1-based acceptance item position (required for `settleItem`)."),
      verdict: z.enum(["met", "not_met", "unknown", "inconclusive", "not_applicable", "refused"]).optional().describe("Acceptance verdict (required for `settleItem`)."),
      idempotencyKey: z.string().optional().describe("Stable retry key. Defaults to this tool-call id."),
    }),
    approval: "write",
    async execute(toolCallId, params, signal, _onUpdate, ctx) {
      const { binding, capability } = docketWriteBinding(ctx);
      if (workerAtTheDoor(ctx, binding)) return refuseWorkerHands(`quest_report ${params.action}`);
      if (!capability) return refuseUnprovisionedRoom();
      const action = params.action;
      const gate = `quest_report ${action}`;
      if (!params.questId?.trim() || !params.attemptId?.trim() || !params.body?.trim()) {
        return refuseDocket("incomplete_action", gate, "questId, attemptId, and body are required");
      }
      // The bearer token binds the claimant's own work. Settlement rides the
      // reviewer's authority instead (guild-hall #167/#171), so demanding a
      // token here would force executors to share a secret across rooms.
      if (action !== "settleItem" && !params.leaseToken?.trim()) {
        return refuseDocket("incomplete_action", gate, "leaseToken is required for progress and submit");
      }
      // The substrate requires authoredRole for settleItem and refuses an
      // executor verdict from the ledger. Naming the missing role here spends
      // no capability on a call that cannot land.
      if (action === "settleItem"
        && (!Number.isInteger(params.itemPosition) || Number(params.itemPosition) < 1
          || !params.verdict || !params.authoredRole)) {
        return refuseDocket("incomplete_action", gate, "settleItem requires itemPosition (1 or greater), verdict, and authoredRole");
      }
      const result = await requestRustDomain(binding, "quest_report", {
        capability,
        idempotencyKey: params.idempotencyKey?.trim() || String(toolCallId),
        questId: params.questId.trim(),
        attemptId: params.attemptId.trim(),
        leaseToken: action === "settleItem" ? undefined : params.leaseToken?.trim(),
        action,
        body: params.body,
        kind: params.kind?.trim() || undefined,
        performedBy: params.performedBy?.trim() || undefined,
        authoredRole: params.authoredRole,
        itemPosition: action === "settleItem" ? params.itemPosition : undefined,
        verdict: action === "settleItem" ? params.verdict : undefined,
      }, signal, true);
      return {
        isError: result.ok !== true,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  registerHouseTool(pi, {
    name: "quest_evidence",
    label: "Athanor Quest Evidence",
    description: "Read one quest's evidence: full receipt bodies, ledger events, and acceptance items with their verdicts. A read with no capability, like the board. An independent reviewer judges primary receipts here, never a claimant's summary of them.",
    parameters: z.object({
      questId: z.string().describe("Quest whose evidence to read."),
      limit: z.number().int().min(1).max(4294967295).optional().describe("Maximum receipts and events, separately; positive integer, default 50."),
    }),
    approval: "read",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const { binding } = hostBinding(ctx);
      if (!params.questId?.trim()) return refuseDocket("incomplete_action", "quest_evidence", "questId is required");
      const result = await requestRustDomain(binding, "quest_evidence", {
        questId: params.questId.trim(),
        limit: params.limit,
      }, signal, false);
      return {
        isError: result.ok !== true,
        content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
        details: result,
      };
    },
  });

  // Personal documents stay in the attached home; these tools read and write
  // them through the Host, which refuses traversal, dot segments, links and
  // runtime secrets. Nothing is copied into the workspace.
  registerHouseTool(pi, {
    name: "home_resources",
    label: "Athanor Home Documents",
    description: [
      "List or read the personal documents of this conversation's attached Athanor home.",
      "Paths are relative to the home, '/'-separated. Every result carries the revision a later write must name.",
    ].join("\n"),
    parameters: z.object({
      action: z.enum(["list", "read"]).describe("list documents under prefix, or read one path"),
      path: nonLocalPath(pi, z.string().optional().describe("read: the document path relative to the home")),
      prefix: z.string().optional().describe("list: a directory relative to the home"),
    }),
    approval: "read",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      return sessionToolResult(() => params.action === "read"
        ? homeResource(ctx, { action: "resourceRead", path: String(params.path ?? "") }, signal)
        : homeResource(ctx, { action: "resourceList", ...(params.prefix ? { prefix: params.prefix } : {}) }, signal));
    },
  });
  registerHouseTool(pi, {
    name: "home_resource_write",
    label: "Athanor Home Document Write",
    description: [
      "Write one personal document of this conversation's attached Athanor home.",
      "expectedRevision is the revision your last read or list returned; null creates a new document and refuses an existing one.",
      "A stale revision refuses with revision_conflict and the current revision; read again before retrying.",
    ].join("\n"),
    parameters: z.object({
      path: nonLocalPath(pi, z.string().describe("document path relative to the home")),
      text: z.string().describe("the complete new document text"),
      expectedRevision: z.string().nullable().describe("current revision, or null to create"),
    }),
    approval: "write",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      return sessionToolResult(() => homeResource(ctx, {
        action: "resourceWrite",
        path: params.path,
        text: params.text,
        expectedRevision: params.expectedRevision ?? null,
      }, signal));
    },
  });
  registerHouseTool(pi, {
    name: "house_sessions",
    label: "Athanor Home Sessions",
    description: [
      "Show every harness session the Host has registered for this conversation's home.",
      "The answer covers connected and disconnected instances, launchers, unsupported controls, chat delivery and restarts.",
    ].join("\n"),
    parameters: z.object({}),
    approval: "read",
    async execute(_toolCallId, _params, signal, _onUpdate, ctx) {
      return sessionToolResult(() => homeSessionStatus(ctx, signal));
    },
  });
  registerHouseTool(pi, {
    name: "session_control",
    label: "Athanor Session Control",
    description: [
      "Issue one control to one exact session instance of this home, or read a control's state.",
      "Name the target by the instanceId and conversationId house_sessions reports; there is no room-wide or cwd-wide target, and a control for a conversation the instance no longer holds refuses.",
      "The Host refuses controls a target does not support and targets that are not live. A disconnected lease never authorizes a kill.",
      "Restart relaunches the target's own conversation in a new tab; to restart this session, use request_restart.",
    ].join("\n"),
    parameters: z.object({
      action: z.enum(["issue", "status"]).describe("issue a control, or read the state of an issued one"),
      commandId: z.string().optional().describe("status: the commandId to read; issue: optional retry key (a UUID)"),
      targetInstanceId: z.string().optional().describe("issue: the exact instance id"),
      targetConversationId: z.string().optional().describe("issue: the exact conversation id house_sessions reports for that instance; a stale one refuses"),
      kind: z.enum(SESSION_COMMAND_KINDS).optional().describe("issue: deliver, interrupt, compact, close or restart"),
      text: z.string().optional().describe("deliver: the message text"),
      mode: z.enum(["steer", "followUp"]).optional().describe("deliver: steer the running turn, or follow up after it"),
      instructions: z.string().optional().describe("compact: optional summarizer focus"),
      reason: z.string().optional().describe("close/restart: why; restart requires it"),
    }),
    approval: "write",
    async execute(toolCallId, params, signal, _onUpdate, ctx) {
      if (params.action === "status") {
        if (!params.commandId) return refuseToolResult("status requires commandId");
        return sessionToolResult(() => sessionCommandStatus(ctx, params.commandId, signal));
      }
      if (!params.targetInstanceId || !params.targetConversationId || !params.kind) {
        return refuseToolResult("issue requires targetInstanceId, targetConversationId and kind");
      }
      const payload: Record<string, unknown> =
        params.kind === "deliver" ? { text: params.text ?? "", ...(params.mode ? { mode: params.mode } : {}) }
        : params.kind === "compact" ? (params.instructions ? { instructions: params.instructions } : {})
        : params.kind === "close" ? (params.reason ? { reason: params.reason } : {})
        : params.kind === "restart" ? { reason: params.reason ?? "" }
        : {};
      // A retry of the same tool call reuses its key, so the Host answers it
      // idempotently instead of issuing the control twice.
      const commandId = params.commandId || commandIdFor(toolCallId);
      return sessionToolResult(() => issueSessionCommand(ctx, params.targetInstanceId, params.targetConversationId, params.kind, payload, commandId, signal));
    },
  });

  registerRestartDoor(pi, {
    requestDomain: requestRustDomain,
    registerTool: (definition) => registerHouseTool(pi, definition),
    release,
  });
}
