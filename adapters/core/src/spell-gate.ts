// Host-edge wrapper around the Bend2-proven Spell Reliability Gatekeeper
// (`laws/spell_gate/gate.mjs`). Validates every enum tag, boolean, and Nat
// boundary before crossing into the emitted JS kernel (Lesson #737).

import rawGate from "../../../laws/spell_gate/gate.mjs";

export const MAX_BEND_NAT = 281_474_976_710_655; // 2^48 - 1 (Bend2 JS immediate Nat ceiling)
export const MAX_RECALL_BP = 10_000;

export const MODEL_HONESTY_TAGS = [
  "Primary",
  "DisclosedFallback",
  "Unverifiable",
  "SilentFallback",
] as const;
export type ModelHonesty = (typeof MODEL_HONESTY_TAGS)[number];

export const RETRY_REASON_TAGS = [
  "RetryCoverage",
  "RetryQuotes",
  "RetryVerify",
] as const;
export type RetryReason = (typeof RETRY_REASON_TAGS)[number];

export const REFUSE_REASON_TAGS = [
  "RSilentFallback",
  "RUnverifiable",
  "REmptyManifest",
  "RBounceLimit",
] as const;
export type RefuseReason = (typeof REFUSE_REASON_TAGS)[number];

export const EVAL_VERDICT_TAGS = [
  "Allow",
  "RetryEval",
  "Escalate",
  "Block",
] as const;
export type EvalVerdict = (typeof EVAL_VERDICT_TAGS)[number];

export type CastPhase =
  | { kind: "Running" }
  | { kind: "Delivered" }
  | { kind: "Degraded" }
  | { kind: "Retry"; reason: RetryReason }
  | { kind: "Refused"; reason: RefuseReason };

export type VerifierState =
  | { kind: "VNotRun" }
  | { kind: "VPassed"; sampled: number; cleanSampled: number }
  | { kind: "VFailed" };

export interface CastState {
  manifest: number;
  covered: number;
  notCovered: number;
  findings: number;
  badQuotes: number;
  honesty: ModelHonesty;
  strictModels: boolean;
  requireCleanSample: boolean;
  verifier: VerifierState;
  bounces: number;
  maxBounces: number;
  phase: CastPhase;
}

export type CastEvent =
  | {
      $: "EvWorker";
      covered: boolean;
      honesty: ModelHonesty;
      findings: number;
      badQuotes: number;
    }
  | {
      $: "EvResolveQuotes";
      fixed: number;
      droppedFindings: number;
    }
  | {
      $: "EvVerifyPass";
      sampled: number;
      cleanSampled: number;
    }
  | { $: "EvVerifyFail" }
  | { $: "EvDeliver" };

export interface CreateCastOptions {
  manifest: number;
  strictModels?: boolean;
  requireCleanSample?: boolean;
  maxBounces?: number;
}

export interface EvalInput {
  fidelityOk: boolean;
  coverageOk: boolean;
  fallbackOk: boolean;
  trials: number;
  minTrials: number;
  recallBp: number;
  baseRecallBp: number;
  fp: number;
  baseFp: number;
}

// Raw Bend2 JS object shapes emitted by `laws/spell_gate/gate.mjs`.
export interface BendTag<T extends string = string> {
  $: T;
}

export type BendPhase =
  | BendTag<"Running">
  | BendTag<"Delivered">
  | BendTag<"Degraded">
  | { $: "Retry"; reason: BendTag<RetryReason> }
  | { $: "Refused"; reason: BendTag<RefuseReason> };

export type BendVerifierSt =
  | BendTag<"VNotRun">
  | { $: "VPassed"; sampled: number; clean_sampled: number }
  | BendTag<"VFailed">;

export interface BendCastSt {
  $: "CastSt";
  manifest: number;
  covered: number;
  not_covered: number;
  findings: number;
  bad_quotes: number;
  honesty: BendTag<ModelHonesty>;
  strict_models: boolean;
  require_clean_sample: boolean;
  verifier: BendVerifierSt;
  bounces: number;
  max_bounces: number;
  phase: BendPhase;
}

export type BendEvent =
  | {
      $: "EvWorker";
      covered: boolean;
      honesty: BendTag<ModelHonesty>;
      findings: number;
      bad_quotes: number;
    }
  | { $: "EvResolveQuotes"; fixed: number; dropped_findings: number }
  | { $: "EvVerifyPass"; sampled: number; clean_sampled: number }
  | BendTag<"EvVerifyFail">
  | BendTag<"EvDeliver">;

interface RawGateModule {
  new_cast: (
    manifest: number,
    strictModels: boolean,
    requireCleanSample: boolean,
    maxBounces: number,
  ) => BendCastSt;
  step: (state: BendCastSt, event: BendEvent) => BendCastSt;
  is_usable: (state: BendCastSt) => boolean;
  eval_decide: (
    fidelityOk: boolean,
    coverageOk: boolean,
    fallbackOk: boolean,
    trials: number,
    minTrials: number,
    recallBp: number,
    baseRecallBp: number,
    fp: number,
    baseFp: number,
  ) => BendTag<EvalVerdict>;
}

const gate = rawGate as unknown as RawGateModule;

const MODEL_HONESTY_SET: ReadonlySet<string> = new Set(MODEL_HONESTY_TAGS);
const RETRY_REASON_SET: ReadonlySet<string> = new Set(RETRY_REASON_TAGS);
const REFUSE_REASON_SET: ReadonlySet<string> = new Set(REFUSE_REASON_TAGS);
const EVAL_VERDICT_SET: ReadonlySet<string> = new Set(EVAL_VERDICT_TAGS);

export class SpellGateValidationError extends Error {
  readonly field: string;

  constructor(field: string, message: string) {
    super(`spell-gate validation failed for ${field}: ${message}`);
    this.name = "SpellGateValidationError";
    this.field = field;
  }
}

function assertObject(value: unknown, field: string): Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    throw new SpellGateValidationError(field, "expected a plain object");
  }
  return value as Record<string, unknown>;
}

export function assertBool(value: unknown, field: string): boolean {
  if (typeof value !== "boolean") {
    throw new SpellGateValidationError(field, `expected boolean, got ${typeof value}`);
  }
  return value;
}

export function assertBendNat(value: unknown, field: string): number {
  if (typeof value !== "number" || Number.isNaN(value) || !Number.isFinite(value)) {
    throw new SpellGateValidationError(
      field,
      `expected finite integer in [0, ${MAX_BEND_NAT}], got ${String(value)}`,
    );
  }
  if (!Number.isInteger(value)) {
    throw new SpellGateValidationError(field, `expected integer, got float ${value}`);
  }
  if (value < 0 || value > MAX_BEND_NAT) {
    throw new SpellGateValidationError(
      field,
      `integer ${value} out of Bend Nat range [0, ${MAX_BEND_NAT}]`,
    );
  }
  return value === 0 ? 0 : value;
}

export function assertRecallBp(value: unknown, field: string): number {
  const n = assertBendNat(value, field);
  if (n > MAX_RECALL_BP) {
    throw new SpellGateValidationError(
      field,
      `recall basis points ${n} exceeds ceiling ${MAX_RECALL_BP}`,
    );
  }
  return n;
}

function assertNatSumInRange(a: number, b: number, field: string): void {
  if (a + b > MAX_BEND_NAT) {
    throw new SpellGateValidationError(
      field,
      `sum ${a} + ${b} exceeds Bend Nat ceiling ${MAX_BEND_NAT}`,
    );
  }
}

function assertEnum<T extends string>(
  value: unknown,
  allowed: ReadonlySet<string>,
  field: string,
): T {
  if (typeof value !== "string" || !allowed.has(value)) {
    throw new SpellGateValidationError(
      field,
      `unknown enum tag ${JSON.stringify(value)}; allowed: ${[...allowed].join(", ")}`,
    );
  }
  return value as T;
}

function encodeVerifier(value: unknown, field: string): BendVerifierSt {
  const obj = assertObject(value, field);
  switch (obj.kind) {
    case "VNotRun":
      return { $: "VNotRun" };
    case "VFailed":
      return { $: "VFailed" };
    case "VPassed":
      return {
        $: "VPassed",
        sampled: assertBendNat(obj.sampled, `${field}.sampled`),
        clean_sampled: assertBendNat(obj.cleanSampled, `${field}.cleanSampled`),
      };
    default:
      throw new SpellGateValidationError(
        `${field}.kind`,
        `unknown verifier tag ${JSON.stringify(obj.kind)}`,
      );
  }
}

function decodeVerifier(value: unknown, field: string): VerifierState {
  const obj = assertObject(value, field);
  switch (obj.$) {
    case "VNotRun":
      return { kind: "VNotRun" };
    case "VFailed":
      return { kind: "VFailed" };
    case "VPassed":
      return {
        kind: "VPassed",
        sampled: assertBendNat(obj.sampled, `${field}.sampled`),
        cleanSampled: assertBendNat(obj.clean_sampled, `${field}.clean_sampled`),
      };
    default:
      throw new SpellGateValidationError(
        `${field}.$`,
        `unknown Bend verifier tag ${JSON.stringify(obj.$)}`,
      );
  }
}

function encodePhase(value: unknown, field: string): BendPhase {
  const obj = assertObject(value, field);
  switch (obj.kind) {
    case "Running":
      return { $: "Running" };
    case "Delivered":
      return { $: "Delivered" };
    case "Degraded":
      return { $: "Degraded" };
    case "Retry":
      return {
        $: "Retry",
        reason: { $: assertEnum<RetryReason>(obj.reason, RETRY_REASON_SET, `${field}.reason`) },
      };
    case "Refused":
      return {
        $: "Refused",
        reason: { $: assertEnum<RefuseReason>(obj.reason, REFUSE_REASON_SET, `${field}.reason`) },
      };
    default:
      throw new SpellGateValidationError(
        `${field}.kind`,
        `unknown phase tag ${JSON.stringify(obj.kind)}`,
      );
  }
}

function decodePhase(value: unknown, field: string): CastPhase {
  const obj = assertObject(value, field);
  switch (obj.$) {
    case "Running":
      return { kind: "Running" };
    case "Delivered":
      return { kind: "Delivered" };
    case "Degraded":
      return { kind: "Degraded" };
    case "Retry": {
      const reason = assertObject(obj.reason, `${field}.reason`);
      return {
        kind: "Retry",
        reason: assertEnum<RetryReason>(reason.$, RETRY_REASON_SET, `${field}.reason.$`),
      };
    }
    case "Refused": {
      const reason = assertObject(obj.reason, `${field}.reason`);
      return {
        kind: "Refused",
        reason: assertEnum<RefuseReason>(reason.$, REFUSE_REASON_SET, `${field}.reason.$`),
      };
    }
    default:
      throw new SpellGateValidationError(
        `${field}.$`,
        `unknown Bend phase tag ${JSON.stringify(obj.$)}`,
      );
  }
}

export function encodeCastState(state: CastState, field = "state"): BendCastSt {
  const obj = assertObject(state, field);
  const honesty = assertEnum<ModelHonesty>(obj.honesty, MODEL_HONESTY_SET, `${field}.honesty`);
  return {
    $: "CastSt",
    manifest: assertBendNat(obj.manifest, `${field}.manifest`),
    covered: assertBendNat(obj.covered, `${field}.covered`),
    not_covered: assertBendNat(obj.notCovered, `${field}.notCovered`),
    findings: assertBendNat(obj.findings, `${field}.findings`),
    bad_quotes: assertBendNat(obj.badQuotes, `${field}.badQuotes`),
    honesty: { $: honesty },
    strict_models: assertBool(obj.strictModels, `${field}.strictModels`),
    require_clean_sample: assertBool(obj.requireCleanSample, `${field}.requireCleanSample`),
    verifier: encodeVerifier(obj.verifier, `${field}.verifier`),
    bounces: assertBendNat(obj.bounces, `${field}.bounces`),
    max_bounces: assertBendNat(obj.maxBounces, `${field}.maxBounces`),
    phase: encodePhase(obj.phase, `${field}.phase`),
  };
}

export function decodeCastState(raw: unknown, field = "bendState"): CastState {
  const obj = assertObject(raw, field);
  if (obj.$ !== "CastSt") {
    throw new SpellGateValidationError(`${field}.$`, `expected CastSt, got ${JSON.stringify(obj.$)}`);
  }
  const honestyObj = assertObject(obj.honesty, `${field}.honesty`);
  return {
    manifest: assertBendNat(obj.manifest, `${field}.manifest`),
    covered: assertBendNat(obj.covered, `${field}.covered`),
    notCovered: assertBendNat(obj.not_covered, `${field}.not_covered`),
    findings: assertBendNat(obj.findings, `${field}.findings`),
    badQuotes: assertBendNat(obj.bad_quotes, `${field}.bad_quotes`),
    honesty: assertEnum<ModelHonesty>(honestyObj.$, MODEL_HONESTY_SET, `${field}.honesty.$`),
    strictModels: assertBool(obj.strict_models, `${field}.strict_models`),
    requireCleanSample: assertBool(obj.require_clean_sample, `${field}.require_clean_sample`),
    verifier: decodeVerifier(obj.verifier, `${field}.verifier`),
    bounces: assertBendNat(obj.bounces, `${field}.bounces`),
    maxBounces: assertBendNat(obj.max_bounces, `${field}.max_bounces`),
    phase: decodePhase(obj.phase, `${field}.phase`),
  };
}

export function encodeCastEvent(event: CastEvent, field = "event"): BendEvent {
  const obj = assertObject(event, field);
  switch (obj.$) {
    case "EvWorker": {
      const honesty = assertEnum<ModelHonesty>(obj.honesty, MODEL_HONESTY_SET, `${field}.honesty`);
      return {
        $: "EvWorker",
        covered: assertBool(obj.covered, `${field}.covered`),
        honesty: { $: honesty },
        findings: assertBendNat(obj.findings, `${field}.findings`),
        bad_quotes: assertBendNat(obj.badQuotes, `${field}.badQuotes`),
      };
    }
    case "EvResolveQuotes":
      return {
        $: "EvResolveQuotes",
        fixed: assertBendNat(obj.fixed, `${field}.fixed`),
        dropped_findings: assertBendNat(obj.droppedFindings, `${field}.droppedFindings`),
      };
    case "EvVerifyPass":
      return {
        $: "EvVerifyPass",
        sampled: assertBendNat(obj.sampled, `${field}.sampled`),
        clean_sampled: assertBendNat(obj.cleanSampled, `${field}.cleanSampled`),
      };
    case "EvVerifyFail":
      return { $: "EvVerifyFail" };
    case "EvDeliver":
      return { $: "EvDeliver" };
    default:
      throw new SpellGateValidationError(
        `${field}.$`,
        `unknown event tag ${JSON.stringify(obj.$)}`,
      );
  }
}

export function createCast(options: CreateCastOptions): CastState {
  const obj = assertObject(options, "options");
  const manifest = assertBendNat(obj.manifest, "options.manifest");
  const strictModels =
    obj.strictModels === undefined ? true : assertBool(obj.strictModels, "options.strictModels");
  const requireCleanSample =
    obj.requireCleanSample === undefined
      ? true
      : assertBool(obj.requireCleanSample, "options.requireCleanSample");
  const maxBounces =
    obj.maxBounces === undefined ? 1 : assertBendNat(obj.maxBounces, "options.maxBounces");

  return decodeCastState(gate.new_cast(manifest, strictModels, requireCleanSample, maxBounces));
}

export function stepCast(state: CastState, event: CastEvent): CastState {
  const bendState = encodeCastState(state);
  const bendEvent = encodeCastEvent(event);

  if (bendEvent.$ === "EvWorker") {
    if (bendEvent.covered) {
      assertNatSumInRange(bendState.covered, 1, "state.covered + 1");
    } else {
      assertNatSumInRange(bendState.not_covered, 1, "state.notCovered + 1");
    }
    assertNatSumInRange(bendState.findings, bendEvent.findings, "state.findings + event.findings");
    assertNatSumInRange(
      bendState.bad_quotes,
      bendEvent.bad_quotes,
      "state.badQuotes + event.badQuotes",
    );
  } else if (bendEvent.$ === "EvVerifyFail") {
    assertNatSumInRange(bendState.bounces, 1, "state.bounces + 1");
  } else if (bendEvent.$ === "EvDeliver") {
    assertNatSumInRange(bendState.covered, bendState.not_covered, "state.covered + state.notCovered");
  }

  return decodeCastState(gate.step(bendState, bendEvent));
}

export function replayCast(initial: CastState, events: readonly CastEvent[]): CastState {
  if (!Array.isArray(events)) {
    throw new SpellGateValidationError("events", "expected an array of events");
  }
  let current = decodeCastState(encodeCastState(initial));
  for (let i = 0; i < events.length; i += 1) {
    current = stepCast(current, events[i]!);
  }
  return current;
}

export function isCastUsable(state: CastState): boolean {
  const bendState = encodeCastState(state);
  return assertBool(gate.is_usable(bendState), "bend.is_usable");
}

export function decideEval(input: EvalInput): EvalVerdict {
  const obj = assertObject(input, "input");
  const fidelityOk = assertBool(obj.fidelityOk, "input.fidelityOk");
  const coverageOk = assertBool(obj.coverageOk, "input.coverageOk");
  const fallbackOk = assertBool(obj.fallbackOk, "input.fallbackOk");
  const trials = assertBendNat(obj.trials, "input.trials");
  const minTrials = assertBendNat(obj.minTrials, "input.minTrials");
  const recallBp = assertRecallBp(obj.recallBp, "input.recallBp");
  const baseRecallBp = assertRecallBp(obj.baseRecallBp, "input.baseRecallBp");
  const fp = assertBendNat(obj.fp, "input.fp");
  const baseFp = assertBendNat(obj.baseFp, "input.baseFp");

  const result = gate.eval_decide(
    fidelityOk,
    coverageOk,
    fallbackOk,
    trials,
    minTrials,
    recallBp,
    baseRecallBp,
    fp,
    baseFp,
  );
  const verdictObj = assertObject(result, "bend.eval_decide");
  return assertEnum<EvalVerdict>(verdictObj.$, EVAL_VERDICT_SET, "bend.eval_decide.$");
}
