import { createHash } from "node:crypto";
import { accessSync, constants, lstatSync, mkdirSync, readFileSync, realpathSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import type { HostBinding } from "./host.ts";
import { materializeStagePacket } from "./stage-packet.ts";

const HEADER = "Athanor-Worker-Scope: ";
const SCOPE_LINE = /^\s*Athanor-Worker-Scope\b/im;
const STAGES = ["start", "plan", "build", "prove"] as const;
const STAGE_NAMES = new Set<string>([...STAGES, "ship"]);
const CHOOSE = `Start the slot's task with ${HEADER}{"projectRoot":"/absolute/project"} or, for genuinely nonproject work, ${HEADER}{"roomOnly":true}.`;

type Project = { projectRoot: string; stages: readonly string[] };
export type WorkerScope = Project | { roomOnly: true };
export type WorkerAdmission = { scope: WorkerScope; packet?: { file: string; sha256: string } };

export function hasScopeHeader(value: string): boolean {
  return SCOPE_LINE.test(value);
}

export function splitWorkerScope(value: string): { task: string; declaration?: WorkerScope } {
  if (!hasScopeHeader(value)) return { task: value };
  const end = value.indexOf("\n");
  if (!value.startsWith(HEADER) || end < 0 || hasScopeHeader(value.slice(end + 1))) {
    throw new Error(`Expected one scope declaration on the first line of the task. ${CHOOSE}`);
  }
  const json = value.slice(HEADER.length, end);
  const declaration = JSON.parse(json);
  const task = value.slice(end + 1);
  if (declaration && typeof declaration === "object" && !Array.isArray(declaration)) {
    const keys = Object.keys(declaration);
    // JSON.parse keeps the last of two keys. Count actual member names, not colons inside path strings.
    let members = 0;
    for (const string of json.matchAll(/"(?:[^"\\]|\\.)*"(\s*:)?/g)) if (string[1]) members++;
    if (members !== keys.length) throw new Error("The worker scope repeats or nests a field.");
    if (keys.length === 1 && declaration.roomOnly === true) return { task, declaration: { roomOnly: true } };
    if (keys.every((key) => key === "projectRoot" || key === "stages")
      && typeof declaration.projectRoot === "string" && path.isAbsolute(declaration.projectRoot)) {
      const stages = declaration.stages === undefined ? [] : declaration.stages;
      if (Array.isArray(stages) && stages.every((stage) => STAGE_NAMES.has(stage)) && new Set(stages).size === stages.length) {
        return { task, declaration: { projectRoot: declaration.projectRoot, stages } };
      }
    }
  }
  throw new Error(`Invalid worker scope or stage. ${CHOOSE}`);
}

function readableRoot(directory: string): string {
  if (!path.isAbsolute(directory)) throw new Error(`Worker project root must be absolute: ${directory}`);
  const root = realpathSync(directory);
  if (!statSync(root).isDirectory()) throw new Error(`Worker project root is not a directory: ${root}`);
  accessSync(root, constants.R_OK | constants.X_OK);
  return root;
}

/** Only ENOENT proves absence. An inaccessible entry or a dangling policy link is not a waiver. */
function hasEntry(directory: string, name: string): boolean {
  try {
    lstatSync(path.join(directory, name));
    return true;
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return false;
    throw error;
  }
}

export function stagedWorkspace(cwd: string, required: ReadonlySet<string>): string | undefined {
  let directory = readableRoot(cwd);
  for (;;) {
    if (hasEntry(directory, "lessons")) return directory;
    if (required.has(directory)) throw new Error(`Previously required stage policy is missing at ${directory}/lessons.`);
    const parent = path.dirname(directory);
    if (parent === directory || hasEntry(directory, ".git")) return undefined;
    directory = parent;
  }
}

export function resolveWorkerScope(workspace: string | undefined, required: ReadonlySet<string>, inherited?: WorkerScope, declaration?: WorkerScope): WorkerScope {
  const bound = inherited && "projectRoot" in inherited ? inherited : undefined;
  if (workspace && bound && workspace !== bound.projectRoot) throw new Error(`The staged workspace ${workspace} conflicts with the bound project ${bound.projectRoot}.`);
  if (workspace && inherited && "roomOnly" in inherited) throw new Error(`The existing room-only binding cannot replace staged workspace ${workspace}.`);
  const boundRoot = bound?.projectRoot ?? workspace;
  if (declaration && "roomOnly" in declaration) {
    if (boundRoot) throw new Error(`A room-only task cannot replace the bound project ${boundRoot}.`);
    return declaration;
  }
  const selected = declaration?.projectRoot ?? boundRoot;
  if (!selected) {
    if (inherited && "roomOnly" in inherited) return inherited;
    throw new Error(`No staged project is bound to this House task. ${CHOOSE}`);
  }
  const projectRoot = readableRoot(selected);
  if (boundRoot && projectRoot !== boundRoot) throw new Error(`The task cannot replace its bound project ${boundRoot} with ${projectRoot}.`);
  const policyRoot = stagedWorkspace(projectRoot, required);
  if (policyRoot && policyRoot !== projectRoot) throw new Error(`Select the root that owns the stage files: ${policyRoot}`);
  if (!policyRoot) {
    if (workspace === projectRoot || bound?.stages.length || declaration?.stages.length) {
      throw new Error(`Required stage policy is missing at ${projectRoot}/lessons.`);
    }
    return { projectRoot, stages: [] };
  }
  const ship = bound?.stages.includes("ship") || declaration?.stages.includes("ship");
  return { projectRoot, stages: ship ? [...STAGES, "ship"] : STAGES };
}

function digest(bytes: string | Buffer): string {
  return createHash("sha256").update(bytes).digest("hex");
}

const SHA256_HEX = /^[0-9a-f]{64}$/;

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

/** Strict runtime validator for a Host-delivered project admission. */
export function parseWorkerAdmission(value: unknown): WorkerAdmission | undefined {
  if (value === undefined || value === null) return undefined;
  const fail = (detail: string): never => {
    throw new Error(`Worker reservation carries a malformed project binding: ${detail}`);
  };
  if (!isPlainObject(value)) fail("expected an object");
  const keys = Object.keys(value);
  if (!keys.includes("scope") || !keys.every((key) => key === "scope" || key === "packet")) {
    fail("unexpected fields");
  }
  const rawScope = value.scope;
  if (!isPlainObject(rawScope)) fail("scope must be an object");
  const scopeKeys = Object.keys(rawScope);
  let scope: WorkerScope;
  if (scopeKeys.length === 1 && scopeKeys[0] === "roomOnly") {
    if (rawScope.roomOnly !== true) fail("roomOnly must be true");
    if (value.packet !== undefined) fail("room-only binding cannot carry a stage packet");
    return { scope: { roomOnly: true } };
  }
  if (scopeKeys.length !== 2 || !scopeKeys.includes("projectRoot") || !scopeKeys.includes("stages")) {
    fail("invalid scope shape");
  }
  const projectRoot = rawScope.projectRoot;
  const stages = rawScope.stages;
  if (typeof projectRoot !== "string" || !projectRoot.trim() || !path.isAbsolute(projectRoot)) {
    fail("projectRoot must be an absolute path");
  }
  if (!Array.isArray(stages) || !stages.every((stage) => typeof stage === "string" && STAGE_NAMES.has(stage))
    || new Set(stages).size !== stages.length) {
    fail("invalid stages");
  }
  scope = { projectRoot, stages: [...stages] };
  if (stages.length === 0) {
    if (value.packet !== undefined) fail("unstaged binding cannot carry a stage packet");
    return { scope };
  }
  const rawPacket = value.packet;
  if (!isPlainObject(rawPacket)) fail("staged binding requires a packet");
  const packetKeys = Object.keys(rawPacket);
  if (packetKeys.length !== 2 || !packetKeys.includes("file") || !packetKeys.includes("sha256")) {
    fail("invalid packet fields");
  }
  if (typeof rawPacket.file !== "string" || !rawPacket.file.trim() || !path.isAbsolute(rawPacket.file)) {
    fail("packet.file must be an absolute path");
  }
  if (typeof rawPacket.sha256 !== "string" || !SHA256_HEX.test(rawPacket.sha256)) {
    fail("packet.sha256 must be 64 lowercase hex characters");
  }
  return { scope, packet: { file: rawPacket.file, sha256: rawPacket.sha256 } };
}

export function sameWorkerAdmission(left: WorkerAdmission, right: WorkerAdmission): boolean {
  if ("roomOnly" in left.scope || "roomOnly" in right.scope) {
    return "roomOnly" in left.scope && "roomOnly" in right.scope && !left.packet && !right.packet;
  }
  if (left.scope.projectRoot !== right.scope.projectRoot) return false;
  if (left.scope.stages.length !== right.scope.stages.length) return false;
  if (!left.scope.stages.every((stage, index) => stage === right.scope.stages[index])) return false;
  if (!left.packet && !right.packet) return true;
  return Boolean(left.packet && right.packet && left.packet.file === right.packet.file && left.packet.sha256 === right.packet.sha256);
}

/** The only accepted packet path comes from our reservation, never from a task or dispatch receipt. */
export function openStagePacket(admission: WorkerAdmission | undefined): string | undefined {
  if (!admission) throw new Error("Worker reservation has no verified project binding. Start a fresh scoped task.");
  if (!("projectRoot" in admission.scope) || !admission.scope.stages.length) return undefined;
  const packet = admission.packet;
  if (!packet || !lstatSync(packet.file).isFile()) throw new Error("The reserved project stage packet is not a regular file.");
  const bytes = readFileSync(packet.file);
  if (digest(bytes) !== packet.sha256) throw new Error(`The reserved stage packet changed: ${packet.file}`);
  return bytes.toString("utf8");
}

/** One canonical fetch and one immutable artifact per distinct project/stage set in a call. */
export function admissionReader(binding: HostBinding, ctx: any) {
  const pending = new Map<string, Promise<WorkerAdmission>>();
  const signal = AbortSignal.timeout(10_000);
  async function read(scope: WorkerScope): Promise<WorkerAdmission> {
    if (!("projectRoot" in scope) || !scope.stages.length) return { scope };
    const root = ctx.sessionManager?.getArtifactsDir?.();
    if (typeof root !== "string" || !path.isAbsolute(root)) throw new Error("Staged workers require a persistent OMP session artifacts directory.");
    const body = await materializeStagePacket(binding, scope.projectRoot, scope.stages, signal);
    signal.throwIfAborted();
    const sha256 = digest(body);
    const directory = path.join(root, "athanor-stage-packets");
    mkdirSync(directory, { recursive: true, mode: 0o700 });
    if (!lstatSync(directory).isDirectory()) throw new Error(`Stage packet directory is not a directory: ${directory}`);
    const file = path.join(directory, `${sha256}.md`);
    try {
      writeFileSync(file, body, { flag: "wx", mode: 0o600 });
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "EEXIST") throw error;
    }
    const admission = { scope, packet: { file, sha256 } };
    openStagePacket(admission);
    return admission;
  }
  return (scope: WorkerScope): Promise<WorkerAdmission> => {
    const key = JSON.stringify(scope);
    let admission = pending.get(key);
    if (!admission) pending.set(key, admission = read(scope));
    return admission;
  };
}

export function scopedAssignment(task: string, admission: WorkerAdmission): string {
  const { scope, packet } = admission;
  if ("roomOnly" in scope) return task;
  const delivery = packet
    ? `The House supplies the complete ${scope.stages.join(", ")} stage packet with your model instructions (SHA-256 ${packet.sha256}).`
    : "This project has no lessons/ stage policy.";
  return `${task}\n\nProject root: ${scope.projectRoot}. Use its native isolated checkout if one was created; otherwise target this root, not the directing room.\n${delivery}`;
}

/** These built-in transports intercept the actual request before sending it and honor the active abort signal. */
export function requireStageTransport(ctx: any): void {
  const api = ctx.model?.api;

  if (api === "anthropic-messages" && ctx.model.provider === "anthropic") return;

  if (api !== "openai-responses" && api !== "openai-codex-responses" && api !== "openai-completions" && api !== "google-interactions") {
    throw new Error(`Unsupported staged-worker provider transport ${api ?? "(unknown)"}. Use native Anthropic Messages, OpenAI Responses, Codex Responses, Chat Completions, or Google Interactions with text instructions.`);
  }
}

/** Check model instruction fields only. A digest, tool schema, image, or a mention in task text is not delivery. */
export function requireProviderPacket(payload: any, packet: string, ctx: any): void {
  requireStageTransport(ctx);
  const hasText = (value: any, allowInputText = true): boolean => typeof value === "string" ? value.includes(packet)
    : Array.isArray(value) && value.some((part) => (part?.type === "text" || (allowInputText && part?.type === "input_text"))
      && typeof part.text === "string" && part.text.includes(packet));
  const instructionMessage = (value: any) => Array.isArray(value) && value.some((item) =>
    (item?.role === "system" || item?.role === "developer") && (!item.type || item.type === "message") && hasText(item.content));
  const delivered = ctx.model.api === "anthropic-messages" ? hasText(payload?.system, false)
    : ctx.model.api === "google-interactions" ? hasText(payload?.system_instruction, false)
    : ctx.model.api === "openai-completions" ? instructionMessage(payload?.messages)
    : (typeof payload?.instructions === "string" && payload.instructions.includes(packet)) || instructionMessage(payload?.input);

  if (!delivered) throw new Error("The outgoing request lacks the complete reserved stage packet as text instructions. Turn off instruction-image compression or use a supported text-instruction path.");

  const usage = ctx.getContextUsage?.();
  const reserve = payload.max_output_tokens ?? payload.generation_config?.max_output_tokens ?? payload.max_completion_tokens ?? payload.max_tokens ?? ctx.model?.maxTokens;

  if (!Number.isSafeInteger(usage?.tokens) || usage.tokens <= 0 || !Number.isSafeInteger(usage.contextWindow)
    || !Number.isSafeInteger(reserve) || reserve <= 0 || usage.tokens + reserve > usage.contextWindow) {
    throw new Error("Cannot fit the complete worker instructions, current context and output reserve in the selected model window. Use a larger model.");
  }
}
