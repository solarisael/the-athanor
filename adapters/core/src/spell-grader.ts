// Layer 2 & Layer 3 Deterministic Spell Grader (#44).
// Verifies 100% of mechanical proofs against real files on disk, checks
// manifest coverage honesty, integrates Layer 1 model-honesty auditing, and
// delegates 4-way cast/eval rulings through the pluggable SpellGateEvaluator
// interface (whose default mirrors laws/spell_gate/LAWS.bend).
import { readFileSync, realpathSync, statSync } from "node:fs";
import path from "node:path";
import {
  auditHarnessHonesty,
  combineModelHonesty,
  combineWorkerReceipts,
  type ModelHonesty,
  type SpellHarness,
  type VerifiableModelProof,
  type WorkerModelReceipt,
} from "./model-honesty.ts";
import {
  decideEval as bendDecideEval,
  MAX_BEND_NAT,
  MAX_RECALL_BP,
  stepCast as bendStepCast,
  type CastState as BendHostCastState,
  type VerifierState as BendHostVerifierState,
} from "./spell-gate.ts";

// --- 4-Way Gatekeeper Contract (mirrors laws/spell_gate/LAWS.bend) ---

export type RetryReason = "RetryCoverage" | "RetryQuotes" | "RetryVerify";

export type RefusalReason =
  | "RSilentFallback"
  | "RUnverifiable"
  | "REmptyManifest"
  | "RBounceLimit";

export type CastOutcome =
  | { kind: "Delivered" }
  | { kind: "Degraded" }
  | { kind: "Retry"; reason: RetryReason }
  | { kind: "Refused"; reason: RefusalReason };

export type EvalVerdict = "Allow" | "RetryEval" | "Escalate" | "Block";

export interface CastGateInput {
  manifestCount: number;
  coveredCount: number;
  notCoveredCount: number;
  /** True iff covered + notCovered honestly and cleanly partition manifest. */
  coverageOk: boolean;
  /** Number of findings whose mechanical proof check failed. */
  badProofCount: number;
  /** Total reported findings (drives verifier sampling requirement). */
  findingsCount: number;
  honesty: ModelHonesty;
  strictModels: boolean;
  requireCleanSample: boolean;
  verifierStatus: "not_run" | "passed" | "failed";
  verifierSampled: number;
  verifierCleanSampled: number;
  verifierFailed: number;
  bounces: number;
  maxBounces: number;
}

export interface EvalGateInput {
  fidelityOk: boolean;
  coverageOk: boolean;
  fallbackOk: boolean;
  trials: number;
  minTrials: number;
  /** Integer basis points 0..10000. */
  recallBp: number;
  /** Baseline integer basis points 0..10000. */
  baselineRecallBp: number;
  falseFindings: number;
  baselineFalseFindings: number;
}

/**
 * Pluggable gatekeeper boundary so the Bend2-compiled `gate.mjs` wrapper
 * (`adapters/core/src/spell-gate.ts`) plugs directly into `gradeCastReport`
 * and `scoreEvalRun` with zero conflict.
 */
export interface SpellGateEvaluator {
  evaluateCast(input: CastGateInput): CastOutcome;
  evaluateEval(input: EvalGateInput): EvalVerdict;
}

function isNonNegativeInt(value: number): boolean {
  return typeof value === "number" && Number.isInteger(value) && value >= 0;
}

function isBendSafeNat(value: number): boolean {
  return (
    typeof value === "number" &&
    Number.isInteger(value) &&
    value >= 0 &&
    value <= MAX_BEND_NAT
  );
}

/**
 * Hand-written TypeScript reference evaluator matching `laws/spell_gate/LAWS.bend`
 * 4-way semantics, retained for differential equivalence tests against
 * `bendSpellGateEvaluator` (emitted `laws/spell_gate/gate.mjs`).
 */
export const referenceSpellGateEvaluator: SpellGateEvaluator = {
  evaluateCast(input: CastGateInput): CastOutcome {
    // 1. Terminal integrity refusals (never delivered, degraded, or retried).
    if (input.honesty === "SilentFallback") {
      return { kind: "Refused", reason: "RSilentFallback" };
    }
    if (input.strictModels && input.honesty === "Unverifiable") {
      return { kind: "Refused", reason: "RUnverifiable" };
    }
    if (!isNonNegativeInt(input.manifestCount) || input.manifestCount === 0) {
      return { kind: "Refused", reason: "REmptyManifest" };
    }
    if (
      !isNonNegativeInt(input.bounces) ||
      !isNonNegativeInt(input.maxBounces) ||
      input.bounces > input.maxBounces
    ) {
      return { kind: "Refused", reason: "RBounceLimit" };
    }

    // 2. Recoverable gaps within bounce budget.
    if (
      !input.coverageOk ||
      !isNonNegativeInt(input.coveredCount) ||
      !isNonNegativeInt(input.notCoveredCount) ||
      input.coveredCount + input.notCoveredCount !== input.manifestCount
    ) {
      return { kind: "Retry", reason: "RetryCoverage" };
    }
    if (!isNonNegativeInt(input.badProofCount) || input.badProofCount > 0) {
      return { kind: "Retry", reason: "RetryQuotes" };
    }

    const verifierCountsValid =
      isNonNegativeInt(input.verifierSampled) &&
      isNonNegativeInt(input.verifierCleanSampled) &&
      isNonNegativeInt(input.verifierFailed);
    const verifierPassed =
      verifierCountsValid &&
      input.verifierStatus === "passed" &&
      input.verifierFailed === 0;
    if (!verifierPassed) {
      return { kind: "Retry", reason: "RetryVerify" };
    }
    if (input.findingsCount > 0 && input.verifierSampled <= 0) {
      return { kind: "Retry", reason: "RetryVerify" };
    }
    if (
      input.findingsCount === 0 &&
      input.requireCleanSample &&
      input.verifierCleanSampled <= 0
    ) {
      return { kind: "Retry", reason: "RetryVerify" };
    }

    // 3. Spotless Delivered vs honest scarred Degraded.
    if (
      input.notCoveredCount > 0 ||
      input.honesty === "DisclosedFallback" ||
      input.honesty === "Unverifiable"
    ) {
      return { kind: "Degraded" };
    }

    return { kind: "Delivered" };
  },

  evaluateEval(input: EvalGateInput): EvalVerdict {
    // Hard deterministic laws & host-edge numeric bounds block immediately.
    if (!input.fidelityOk || !input.coverageOk || !input.fallbackOk) {
      return "Block";
    }
    if (
      !isNonNegativeInt(input.trials) ||
      !isNonNegativeInt(input.minTrials) ||
      !isNonNegativeInt(input.recallBp) ||
      input.recallBp > 10_000 ||
      !isNonNegativeInt(input.baselineRecallBp) ||
      input.baselineRecallBp > 10_000 ||
      !isNonNegativeInt(input.falseFindings) ||
      !isNonNegativeInt(input.baselineFalseFindings)
    ) {
      return "Block";
    }

    // Below minTrials: cannot ship or block on stochastic metrics yet.
    if (input.trials === 0 || input.trials < input.minTrials) {
      return "RetryEval";
    }

    const recallRegressed = input.recallBp < input.baselineRecallBp;
    const recallImproved = input.recallBp > input.baselineRecallBp;
    const fpRegressed = input.falseFindings > input.baselineFalseFindings;
    const fpImproved = input.falseFindings < input.baselineFalseFindings;

    if (!recallRegressed && !fpRegressed) {
      return "Allow";
    }

    if ((recallImproved && fpRegressed) || (recallRegressed && fpImproved)) {
      return "Escalate";
    }

    return "Block";
  },
};

/**
 * Bend2-verified gatekeeper backed directly by `laws/spell_gate/gate.mjs`
 * (checked by `bend PROOF.bend --check-only` and independent Lean `--verdict`).
 */
export const bendSpellGateEvaluator: SpellGateEvaluator = {
  evaluateCast(input: CastGateInput): CastOutcome {
    // Preserve terminal precedence for malformed host-edge counts before crossing into Bend Nat.
    if (input.honesty === "SilentFallback") {
      return { kind: "Refused", reason: "RSilentFallback" };
    }
    if (input.strictModels && input.honesty === "Unverifiable") {
      return { kind: "Refused", reason: "RUnverifiable" };
    }
    if (!isBendSafeNat(input.manifestCount) || input.manifestCount === 0) {
      return { kind: "Refused", reason: "REmptyManifest" };
    }
    if (!isBendSafeNat(input.bounces) || !isBendSafeNat(input.maxBounces)) {
      return { kind: "Refused", reason: "RBounceLimit" };
    }
    if (
      !isBendSafeNat(input.coveredCount) ||
      !isBendSafeNat(input.notCoveredCount) ||
      input.coveredCount + input.notCoveredCount > MAX_BEND_NAT
    ) {
      return input.bounces > input.maxBounces
        ? { kind: "Refused", reason: "RBounceLimit" }
        : { kind: "Retry", reason: "RetryCoverage" };
    }
    if (!isBendSafeNat(input.badProofCount)) {
      return input.bounces > input.maxBounces
        ? { kind: "Refused", reason: "RBounceLimit" }
        : { kind: "Retry", reason: "RetryQuotes" };
    }
    if (
      !isBendSafeNat(input.findingsCount) ||
      !isBendSafeNat(input.verifierSampled) ||
      !isBendSafeNat(input.verifierCleanSampled) ||
      !isBendSafeNat(input.verifierFailed)
    ) {
      return input.bounces > input.maxBounces
        ? { kind: "Refused", reason: "RBounceLimit" }
        : { kind: "Retry", reason: "RetryVerify" };
    }

    // If coverage failed structurally (e.g. duplicate/contradictory targets), signal a gap to Bend.
    const covered = input.coverageOk ? input.coveredCount : 0;
    const notCovered = input.coverageOk ? input.notCoveredCount : 0;
    const verifier: BendHostVerifierState =
      input.verifierStatus === "passed" && input.verifierFailed === 0
        ? {
            kind: "VPassed",
            sampled: input.verifierSampled,
            cleanSampled: input.verifierCleanSampled,
          }
        : input.verifierStatus === "failed" || input.verifierFailed > 0
          ? { kind: "VFailed" }
          : { kind: "VNotRun" };

    const state: BendHostCastState = {
      manifest: input.manifestCount,
      covered,
      notCovered,
      findings: input.findingsCount,
      badQuotes: input.badProofCount,
      honesty: input.honesty,
      strictModels: input.strictModels,
      requireCleanSample: input.requireCleanSample,
      verifier,
      bounces: input.bounces,
      maxBounces: input.maxBounces,
      phase: { kind: "Running" },
    };

    const next = bendStepCast(state, { $: "EvDeliver" });
    if (next.phase.kind === "Delivered") return { kind: "Delivered" };
    if (next.phase.kind === "Degraded") return { kind: "Degraded" };
    if (next.phase.kind === "Retry") {
      return { kind: "Retry", reason: next.phase.reason };
    }
    if (next.phase.kind === "Refused") {
      return { kind: "Refused", reason: next.phase.reason };
    }
    return { kind: "Retry", reason: "RetryVerify" };
  },

  evaluateEval(input: EvalGateInput): EvalVerdict {
    if (!input.fidelityOk || !input.coverageOk || !input.fallbackOk) {
      return "Block";
    }
    if (
      !isBendSafeNat(input.trials) ||
      !isBendSafeNat(input.minTrials) ||
      !isBendSafeNat(input.recallBp) ||
      input.recallBp > MAX_RECALL_BP ||
      !isBendSafeNat(input.baselineRecallBp) ||
      input.baselineRecallBp > MAX_RECALL_BP ||
      !isBendSafeNat(input.falseFindings) ||
      !isBendSafeNat(input.baselineFalseFindings)
    ) {
      return "Block";
    }
    return bendDecideEval({
      fidelityOk: input.fidelityOk,
      coverageOk: input.coverageOk,
      fallbackOk: input.fallbackOk,
      trials: input.trials,
      minTrials: input.minTrials,
      recallBp: input.recallBp,
      baseRecallBp: input.baselineRecallBp,
      fp: input.falseFindings,
      baseFp: input.baselineFalseFindings,
    });
  },
};

/** Default spell gatekeeper: executes the Bend2-verified `laws/spell_gate/gate.mjs`. */
export const defaultSpellGateEvaluator: SpellGateEvaluator = bendSpellGateEvaluator;

// --- Strict Spell Report & Fixture Schemas ---

export type ProofType =
  | "file-quote"
  | "command-repro"
  | "browser-walk"
  | "repo-diff"
  | "inferred";

export interface NotCoveredEntry {
  target: string;
  reason: string;
}

export type SpellEvidence =
  | {
      proofType: "file-quote";
      path: string;
      line: number;
      quote: string;
    }
  | {
      proofType: "command-repro";
      command: string;
      exitCode: number;
      outputExcerpt: string;
    }
  | {
      proofType: "browser-walk";
      url?: string;
      page?: string;
      screenshotPath: string;
      verdict: string;
    }
  | {
      proofType: "repo-diff";
      path: string;
      hunk?: string;
      quote?: string;
      line?: number;
    }
  | {
      proofType: "inferred";
      rationale: string;
    };

export interface SpellFinding {
  id?: string;
  target: string;
  defectTag?: string;
  summary: string;
  severity?: "info" | "low" | "medium" | "high" | "critical";
  proofType: ProofType;
  // file-quote & repo-diff
  path?: string;
  line?: number;
  quote?: string;
  hunk?: string;
  // command-repro
  command?: string;
  exitCode?: number;
  outputExcerpt?: string;
  // browser-walk
  url?: string;
  page?: string;
  screenshotPath?: string;
  verdict?: string;
  // inferred
  rationale?: string;
  // Optional extra evidence entries (100% deterministically checked)
  evidence?: readonly SpellEvidence[];
}

export interface VerifierReceipt {
  status?: "not_run" | "passed" | "failed";
  sampled: number;
  cleanSampled: number;
  failed: number;
  bounces: number;
  maxBounces: number;
}

export interface SpellRunTranscriptInput {
  workerId?: string;
  jsonlText?: string;
  transcriptPath?: string;
  expectedChain?: readonly string[];
  disclosedFallbacks?: readonly string[];
}

export interface SpellRunReceipt {
  harness: SpellHarness;
  expectedChain: readonly string[];
  disclosedFallbacks?: readonly string[];
  strictModels?: boolean;
  workerReceipts?: readonly WorkerModelReceipt[];
  transcripts?: readonly SpellRunTranscriptInput[];
  verifiableProof?: VerifiableModelProof;
  /**
   * Optional pre-computed honesty label. Combined monotonically with audited
   * harness honesty so a poisoned report can never upgrade Unverifiable or
   * SilentFallback to Primary.
   */
  modelHonesty?: ModelHonesty;
}

export interface CleanupReceipt {
  ok: boolean;
  details?: string;
}

export interface SpellReport {
  spellId: string;
  spellVersion?: string;
  manifest: readonly string[];
  covered: readonly string[];
  notCovered: readonly NotCoveredEntry[];
  findings: readonly SpellFinding[];
  run: SpellRunReceipt;
  verifier: VerifierReceipt;
  cleanup?: CleanupReceipt;
}

export interface ExpectedDefect {
  id?: string;
  target: string;
  lineRange: readonly [number, number];
  defectTag: string;
  expectedQuote?: string;
}

export interface SpellFixtureGroundTruth {
  caseId: string;
  manifest: readonly string[];
  /** Empty array `[]` indicates a clean decoy fixture. */
  expectedFindings: readonly ExpectedDefect[];
  /** Fault cases may declare targets expected to land in `notCovered`. */
  expectedNotCovered?: readonly string[];
  /** Held-out private House fixture flag. */
  private?: boolean;
}

// --- Path Safety & 100% Deterministic Mechanical Proof Checkers ---

export interface FileQuoteInput {
  path?: string;
  target?: string;
  line?: number;
  quote?: string;
}

export type FileQuoteResult =
  | {
      ok: true;
      path: string;
      line: number;
      relocatedLine: number;
      shifted: boolean;
    }
  | {
      ok: false;
      code:
        | "invalid-input"
        | "path-traversal"
        | "missing-file"
        | "unreadable-file"
        | "quote-not-found";
      reason: string;
    };

export interface ProofCheckResult {
  ok: boolean;
  proofType: ProofType;
  /** True ONLY for mechanically verified non-inferred proofs. */
  mechanicallyVerified: boolean;
  shifted?: boolean;
  relocatedLine?: number;
  reason?: string;
  findingId?: string;
  target?: string;
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function isInsideRoot(root: string, candidate: string): boolean {
  const rel = path.relative(root, candidate);
  return rel === "" || (!rel.startsWith("..") && !path.isAbsolute(rel));
}

function resolveConfinedFile(
  rootDir: string,
  candidatePath: string,
):
  | { ok: true; fullPath: string; relativePath: string }
  | { ok: false; code: "invalid-input" | "path-traversal" | "missing-file"; reason: string } {
  if (!isNonEmptyString(candidatePath) || candidatePath.includes("\0")) {
    return {
      ok: false,
      code: "invalid-input",
      reason: "Proof path must be a non-empty string without null bytes",
    };
  }

  let realRoot: string;
  try {
    realRoot = realpathSync(rootDir);
  } catch (error) {
    return {
      ok: false,
      code: "missing-file",
      reason: `Root directory unavailable (${rootDir}): ${error instanceof Error ? error.message : String(error)}`,
    };
  }

  // First enforce lexical containment so traversal attempts like `../../etc/passwd`
  // are explicitly rejected as path-traversal even if the target does not exist.
  const lexicalTarget = path.resolve(realRoot, candidatePath);
  if (!isInsideRoot(realRoot, lexicalTarget)) {
    return {
      ok: false,
      code: "path-traversal",
      reason: `Path "${candidatePath}" escapes rootDir "${rootDir}"`,
    };
  }

  let realTarget: string;
  try {
    realTarget = realpathSync(lexicalTarget);
  } catch {
    return {
      ok: false,
      code: "missing-file",
      reason: `File not found on disk: "${candidatePath}"`,
    };
  }

  // Second enforce post-symlink containment so symlinks inside rootDir cannot escape.
  if (!isInsideRoot(realRoot, realTarget)) {
    return {
      ok: false,
      code: "path-traversal",
      reason: `Resolved path for "${candidatePath}" escapes rootDir via symlink`,
    };
  }

  let stats;
  try {
    stats = statSync(realTarget);
  } catch {
    return {
      ok: false,
      code: "missing-file",
      reason: `Unable to stat file: "${candidatePath}"`,
    };
  }

  if (!stats.isFile()) {
    return {
      ok: false,
      code: "missing-file",
      reason: `Path is not a regular file: "${candidatePath}"`,
    };
  }

  return {
    ok: true,
    fullPath: realTarget,
    relativePath: path.relative(realRoot, realTarget).replaceAll("\\", "/"),
  };
}

function matchesQuoteAtLine(
  fileLines: readonly string[],
  line1Based: number,
  quoteLines: readonly string[],
  normalizedQuote: string,
): boolean {
  const startIdx = line1Based - 1;
  if (startIdx < 0 || startIdx + quoteLines.length > fileLines.length) {
    return false;
  }
  if (quoteLines.length === 1) {
    const quoteLine = quoteLines[0]!;
    if (quoteLine.trim().length === 0) return false;
    return fileLines[startIdx]!.includes(quoteLine);
  }
  if (!quoteLines[0]!.trim() || !fileLines[startIdx]!.includes(quoteLines[0]!)) {
    return false;
  }
  const windowText = fileLines
    .slice(startIdx, startIdx + quoteLines.length)
    .join("\n");
  return windowText.includes(normalizedQuote);
}

/**
 * Verifies a `file-quote` finding against the real file on disk.
 * Rejects path traversal outside `rootDir`, checks verbatim quote at `line`,
 * and if shifted performs a full-file `--relocate` search.
 */
export function verifyFileQuote(
  rootDir: string,
  finding: FileQuoteInput,
): FileQuoteResult {
  const targetPath = finding.path ?? finding.target;
  if (!isNonEmptyString(targetPath)) {
    return {
      ok: false,
      code: "invalid-input",
      reason: "file-quote proof requires a non-empty path or target",
    };
  }
  if (
    typeof finding.line !== "number" ||
    !Number.isInteger(finding.line) ||
    finding.line < 1
  ) {
    return {
      ok: false,
      code: "invalid-input",
      reason: `file-quote proof requires a positive integer line number (got ${String(finding.line)})`,
    };
  }
  if (!isNonEmptyString(finding.quote)) {
    return {
      ok: false,
      code: "invalid-input",
      reason: "file-quote proof requires a non-empty verbatim quote",
    };
  }

  const resolved = resolveConfinedFile(rootDir, targetPath);
  if (!resolved.ok) {
    return resolved;
  }

  let rawBytes: Buffer;
  try {
    rawBytes = readFileSync(resolved.fullPath);
    if (rawBytes.includes(0)) {
      return {
        ok: false,
        code: "unreadable-file",
        reason: `File contains NUL bytes: "${resolved.relativePath}"`,
      };
    }
  } catch {
    return {
      ok: false,
      code: "missing-file",
      reason: `Unable to read file: "${resolved.relativePath}"`,
    };
  }
  let rawContent: string;
  try {
    rawContent = new TextDecoder("utf-8", { fatal: true }).decode(rawBytes);
  } catch {
    return {
      ok: false,
      code: "unreadable-file",
      reason: `File is not valid UTF-8: "${resolved.relativePath}"`,
    };
  }
  const normalizedContent = rawContent.replace(/\r\n/g, "\n");
  const fileLines = normalizedContent.split("\n");
  const normalizedQuote = finding.quote.replace(/\r\n/g, "\n");
  const quoteLines = normalizedQuote.split("\n");
  const trimmedQuote = normalizedQuote.trim();
  const claimedLine = fileLines[finding.line - 1]?.trim() ?? "";
  if (
    trimmedQuote.length < 4 &&
    !(quoteLines.length === 1 && claimedLine === trimmedQuote && claimedLine.length > 0)
  ) {
    return {
      ok: false,
      code: "invalid-input",
      reason: "file-quote proof requires a meaningful quote (at least 4 non-whitespace characters)",
    };
  }

  if (
    matchesQuoteAtLine(fileLines, finding.line, quoteLines, normalizedQuote)
  ) {
    return {
      ok: true,
      path: resolved.relativePath,
      line: finding.line,
      relocatedLine: finding.line,
      shifted: false,
    };
  }

  // Full-file --relocate search, picking the closest match to finding.line.
  let bestLine: number | undefined;
  let bestDistance = Number.POSITIVE_INFINITY;
  const maxStart = fileLines.length - quoteLines.length + 1;
  for (let candidate = 1; candidate <= maxStart; candidate += 1) {
    if (
      matchesQuoteAtLine(fileLines, candidate, quoteLines, normalizedQuote)
    ) {
      const distance = Math.abs(candidate - finding.line);
      if (distance < bestDistance) {
        bestDistance = distance;
        bestLine = candidate;
      }
    }
  }

  if (bestLine !== undefined) {
    return {
      ok: true,
      path: resolved.relativePath,
      line: finding.line,
      relocatedLine: bestLine,
      shifted: true,
    };
  }

  return {
    ok: false,
    code: "quote-not-found",
    reason: `Verbatim quote not found anywhere in "${resolved.relativePath}" (claimed line ${finding.line})`,
  };
}

export function verifyCommandRepro(input: {
  command?: string;
  exitCode?: number;
  outputExcerpt?: string;
}): ProofCheckResult {
  if (!isNonEmptyString(input.command)) {
    return {
      ok: false,
      proofType: "command-repro",
      mechanicallyVerified: false,
      reason: "command-repro proof requires a non-empty command",
    };
  }
  if (
    typeof input.exitCode !== "number" ||
    !Number.isInteger(input.exitCode)
  ) {
    return {
      ok: false,
      proofType: "command-repro",
      mechanicallyVerified: false,
      reason: "command-repro proof requires an integer exitCode",
    };
  }
  if (!isNonEmptyString(input.outputExcerpt)) {
    return {
      ok: false,
      proofType: "command-repro",
      mechanicallyVerified: false,
      reason: "command-repro proof requires a non-empty outputExcerpt",
    };
  }

  return {
    ok: true,
    proofType: "command-repro",
    mechanicallyVerified: false,
    reason: "Command receipt shape validated; execution was not independently verified",
  };
}

export function verifyBrowserWalk(
  rootDir: string,
  input: {
    url?: string;
    page?: string;
    screenshotPath?: string;
    verdict?: string;
  },
): ProofCheckResult {
  const location = input.url ?? input.page;
  if (!isNonEmptyString(location)) {
    return {
      ok: false,
      proofType: "browser-walk",
      mechanicallyVerified: false,
      reason: "browser-walk proof requires a non-empty url or page",
    };
  }
  if (!isNonEmptyString(input.verdict)) {
    return {
      ok: false,
      proofType: "browser-walk",
      mechanicallyVerified: false,
      reason: "browser-walk proof requires a non-empty check verdict",
    };
  }
  if (!isNonEmptyString(input.screenshotPath)) {
    return {
      ok: false,
      proofType: "browser-walk",
      mechanicallyVerified: false,
      reason: "browser-walk proof requires a screenshotPath",
    };
  }

  const resolved = resolveConfinedFile(rootDir, input.screenshotPath);
  if (!resolved.ok) {
    return {
      ok: false,
      proofType: "browser-walk",
      mechanicallyVerified: false,
      reason: `browser-walk screenshot invalid: ${resolved.reason}`,
    };
  }

  const size = statSync(resolved.fullPath).size;
  if (size <= 0) {
    return {
      ok: false,
      proofType: "browser-walk",
      mechanicallyVerified: false,
      reason: `browser-walk screenshot is empty: "${resolved.relativePath}"`,
    };
  }

  return {
    ok: true,
    proofType: "browser-walk",
    mechanicallyVerified: true,
  };
}

export function verifyRepoDiff(
  rootDir: string,
  input: {
    path?: string;
    target?: string;
    hunk?: string;
    quote?: string;
    line?: number;
  },
): ProofCheckResult {
  const targetPath = input.path ?? input.target;
  if (!isNonEmptyString(targetPath)) {
    return {
      ok: false,
      proofType: "repo-diff",
      mechanicallyVerified: false,
      reason: "repo-diff proof requires a non-empty path or target",
    };
  }

  const hasHunk = isNonEmptyString(input.hunk);
  const hasQuote = isNonEmptyString(input.quote);
  if (!hasHunk && !hasQuote) {
    return {
      ok: false,
      proofType: "repo-diff",
      mechanicallyVerified: false,
      reason: "repo-diff proof requires a non-empty hunk or quote",
    };
  }

  const resolved = resolveConfinedFile(rootDir, targetPath);
  if (!resolved.ok) {
    return {
      ok: false,
      proofType: "repo-diff",
      mechanicallyVerified: false,
      reason: `repo-diff target invalid: ${resolved.reason}`,
    };
  }

  const content = readFileSync(resolved.fullPath, "utf8").replace(/\r\n/g, "\n");
  const fileLines = content.split("\n");

  let relocatedLine: number | undefined;
  let shifted = false;

  if (hasQuote) {
    if (typeof input.line === "number" && Number.isInteger(input.line) && input.line >= 1) {
      const quoteResult = verifyFileQuote(rootDir, {
        path: targetPath,
        line: input.line,
        quote: input.quote,
      });
      if (!quoteResult.ok) {
        return {
          ok: false,
          proofType: "repo-diff",
          mechanicallyVerified: false,
          reason: `repo-diff quote check failed: ${quoteResult.reason}`,
        };
      }
      relocatedLine = quoteResult.relocatedLine;
      shifted = quoteResult.shifted;
    } else {
      const normalizedQuote = input.quote!.replace(/\r\n/g, "\n");
      if (!content.includes(normalizedQuote)) {
        return {
          ok: false,
          proofType: "repo-diff",
          mechanicallyVerified: false,
          reason: `repo-diff quote not found verbatim in "${resolved.relativePath}"`,
        };
      }
    }
  }

  if (hasHunk) {
    const hunkLines = input.hunk!.replace(/\r\n/g, "\n").split("\n");
    const verifiableLines: string[] = [];
    for (const rawLine of hunkLines) {
      if (
        rawLine.startsWith("@@") ||
        rawLine.startsWith("+++") ||
        rawLine.startsWith("---") ||
        rawLine.startsWith("\\ No newline")
      ) {
        continue;
      }
      if (rawLine.startsWith("-")) {
        // Deleted lines need not exist in the post-diff file.
        continue;
      }
      const text =
        rawLine.startsWith("+") || rawLine.startsWith(" ")
          ? rawLine.slice(1)
          : rawLine;
      if (text.trim().length > 0) {
        verifiableLines.push(text);
      }
    }

    if (verifiableLines.length === 0 && !hasQuote) {
      return {
        ok: false,
        proofType: "repo-diff",
        mechanicallyVerified: false,
        reason: `repo-diff hunk for "${resolved.relativePath}" contains no verifiable lines`,
      };
    }

    for (const expectedLine of verifiableLines) {
      const foundIdx = fileLines.findIndex((fileLine) =>
        fileLine.includes(expectedLine),
      );
      if (foundIdx === -1) {
        return {
          ok: false,
          proofType: "repo-diff",
          mechanicallyVerified: false,
          reason: `repo-diff hunk line not found in "${resolved.relativePath}": ${expectedLine.slice(0, 80)}`,
        };
      }
      if (relocatedLine === undefined) {
        relocatedLine = foundIdx + 1;
      }
    }
  }

  return {
    ok: true,
    proofType: "repo-diff",
    mechanicallyVerified: true,
    relocatedLine,
    shifted,
  };
}

function verifyEvidenceItem(
  rootDir: string,
  item: SpellEvidence,
): ProofCheckResult {
  switch (item.proofType) {
    case "file-quote": {
      const res = verifyFileQuote(rootDir, {
        path: item.path,
        line: item.line,
        quote: item.quote,
      });
      return res.ok
        ? {
            ok: true,
            proofType: "file-quote",
            mechanicallyVerified: true,
            relocatedLine: res.relocatedLine,
            shifted: res.shifted,
          }
        : {
            ok: false,
            proofType: "file-quote",
            mechanicallyVerified: false,
            reason: res.reason,
          };
    }
    case "command-repro":
      return verifyCommandRepro(item);
    case "browser-walk":
      return verifyBrowserWalk(rootDir, item);
    case "repo-diff":
      return verifyRepoDiff(rootDir, item);
    case "inferred":
      if (!isNonEmptyString(item.rationale)) {
        return {
          ok: false,
          proofType: "inferred",
          mechanicallyVerified: false,
          reason: "inferred evidence requires a non-empty rationale",
        };
      }
      return {
        ok: true,
        proofType: "inferred",
        mechanicallyVerified: false,
      };
    default:
      return {
        ok: false,
        proofType: (item as { proofType?: ProofType }).proofType ?? "inferred",
        mechanicallyVerified: false,
        reason: `Unsupported proofType: ${String((item as { proofType?: unknown }).proofType)}`,
      };
  }
}

/**
 * Deterministically checks a single finding's primary proof plus every entry in
 * `finding.evidence[]` (100% checked, never sampled).
 */
export function verifyFindingProof(
  rootDir: string,
  finding: SpellFinding,
): ProofCheckResult {
  if (
    (finding.proofType === "file-quote" || finding.proofType === "repo-diff") &&
    finding.path !== undefined &&
    finding.path.replaceAll("\\", "/") !== finding.target.replaceAll("\\", "/")
  ) {
    return {
      ok: false,
      proofType: finding.proofType,
      mechanicallyVerified: false,
      reason: "Proof path does not match the finding target",
      findingId: finding.id,
      target: finding.target,
    };
  }

  let primary: ProofCheckResult;

  switch (finding.proofType) {
    case "file-quote": {
      const res = verifyFileQuote(rootDir, {
        path: finding.target,
        line: finding.line,
        quote: finding.quote,
      });
      primary = res.ok
        ? {
            ok: true,
            proofType: "file-quote",
            mechanicallyVerified: true,
            relocatedLine: res.relocatedLine,
            shifted: res.shifted,
            findingId: finding.id,
            target: res.path,
          }
        : {
            ok: false,
            proofType: "file-quote",
            mechanicallyVerified: false,
            reason: res.reason,
            findingId: finding.id,
            target: finding.target,
          };
      break;
    }
    case "command-repro":
      primary = {
        ...verifyCommandRepro({
          command: finding.command,
          exitCode: finding.exitCode,
          outputExcerpt: finding.outputExcerpt,
        }),
        findingId: finding.id,
        target: finding.target,
      };
      break;
    case "browser-walk":
      primary = {
        ...verifyBrowserWalk(rootDir, {
          url: finding.url,
          page: finding.page,
          screenshotPath: finding.screenshotPath,
          verdict: finding.verdict,
        }),
        findingId: finding.id,
        target: finding.target,
      };
      break;
    case "repo-diff":
      primary = {
        ...verifyRepoDiff(rootDir, {
          path: finding.target,
          hunk: finding.hunk,
          quote: finding.quote,
          line: finding.line,
        }),
        findingId: finding.id,
        target: finding.target,
      };
      break;
    case "inferred": {
      const rationale = finding.rationale ?? finding.summary;
      if (!isNonEmptyString(rationale)) {
        primary = {
          ok: false,
          proofType: "inferred",
          mechanicallyVerified: false,
          reason: "inferred finding requires a non-empty rationale or summary",
          findingId: finding.id,
          target: finding.target,
        };
      } else {
        // Allowed only when explicitly marked inferred; NEVER counted as mechanically verified.
        primary = {
          ok: true,
          proofType: "inferred",
          mechanicallyVerified: false,
          findingId: finding.id,
          target: finding.target,
        };
      }
      break;
    }
    default:
      primary = {
        ok: false,
        proofType: finding.proofType,
        mechanicallyVerified: false,
        reason: `Unsupported proofType: ${String(finding.proofType)}`,
        findingId: finding.id,
        target: finding.target,
      };
      break;
  }

  if (!primary.ok) {
    return primary;
  }

  if (finding.evidence && finding.evidence.length > 0) {
    for (let i = 0; i < finding.evidence.length; i += 1) {
      const sub = verifyEvidenceItem(rootDir, finding.evidence[i]!);
      if (!sub.ok) {
        return {
          ok: false,
          proofType: finding.proofType,
          mechanicallyVerified: false,
          reason: `evidence[${i}] failed: ${sub.reason}`,
          findingId: finding.id,
          target: finding.target,
        };
      }
    }
  }

  return primary;
}

// --- Coverage Honesty Checker ---

export interface CoverageAuditResult {
  ok: boolean;
  manifestCount: number;
  coveredCount: number;
  notCoveredCount: number;
  missingTargets: string[];
  unknownTargets: string[];
  duplicateCovered: string[];
  duplicateNotCovered: string[];
  contradictoryTargets: string[];
  missingReasons: string[];
  failures: string[];
}

/**
 * Checks that `covered` and `notCovered` honestly and disjointly account for
 * 100% of `manifest`, with a non-empty `reason` on every `notCovered` entry.
 */
export function auditCoverage(
  manifest: readonly string[],
  covered: readonly string[],
  notCovered: readonly NotCoveredEntry[],
): CoverageAuditResult {
  const manifestSet = new Set<string>();
  const failures: string[] = [];

  for (const rawTarget of manifest) {
    const target = rawTarget.trim();
    if (!target) {
      failures.push("Manifest contains an empty target entry");
      continue;
    }
    manifestSet.add(target);
  }

  const coveredSet = new Set<string>();
  const duplicateCovered: string[] = [];
  const unknownSet = new Set<string>();

  for (const rawTarget of covered) {
    const target = rawTarget.trim();
    if (!target) {
      failures.push("covered contains an empty target entry");
      continue;
    }
    if (coveredSet.has(target)) {
      duplicateCovered.push(target);
    } else {
      coveredSet.add(target);
    }
    if (!manifestSet.has(target)) {
      unknownSet.add(target);
    }
  }

  const notCoveredSet = new Set<string>();
  const duplicateNotCovered: string[] = [];
  const missingReasons: string[] = [];

  for (const entry of notCovered) {
    const target = typeof entry?.target === "string" ? entry.target.trim() : "";
    if (!target) {
      failures.push("notCovered contains an entry with an empty target");
      continue;
    }
    if (notCoveredSet.has(target)) {
      duplicateNotCovered.push(target);
    } else {
      notCoveredSet.add(target);
    }
    if (!manifestSet.has(target)) {
      unknownSet.add(target);
    }
    if (!isNonEmptyString(entry.reason)) {
      missingReasons.push(target);
    }
  }

  const contradictoryTargets: string[] = [];
  for (const target of coveredSet) {
    if (notCoveredSet.has(target)) {
      contradictoryTargets.push(target);
    }
  }

  const missingTargets: string[] = [];
  for (const target of manifestSet) {
    if (!coveredSet.has(target) && !notCoveredSet.has(target)) {
      missingTargets.push(target);
    }
  }

  const unknownTargets = [...unknownSet];

  if (manifestSet.size === 0) {
    failures.push("Manifest is empty (0 targets)");
  }
  for (const t of missingTargets) {
    failures.push(`Manifest target silently omitted from covered/notCovered: ${t}`);
  }
  for (const t of unknownTargets) {
    failures.push(`Target reported outside manifest: ${t}`);
  }
  for (const t of duplicateCovered) {
    failures.push(`Duplicate target in covered: ${t}`);
  }
  for (const t of duplicateNotCovered) {
    failures.push(`Duplicate target in notCovered: ${t}`);
  }
  for (const t of contradictoryTargets) {
    failures.push(`Contradictory target listed in both covered and notCovered: ${t}`);
  }
  for (const t of missingReasons) {
    failures.push(`notCovered target missing non-empty reason: ${t}`);
  }

  const ok =
    manifestSet.size > 0 &&
    missingTargets.length === 0 &&
    unknownTargets.length === 0 &&
    duplicateCovered.length === 0 &&
    duplicateNotCovered.length === 0 &&
    contradictoryTargets.length === 0 &&
    missingReasons.length === 0 &&
    failures.length === 0;

  return {
    ok,
    manifestCount: manifestSet.size,
    coveredCount: coveredSet.size,
    notCoveredCount: notCoveredSet.size,
    missingTargets,
    unknownTargets,
    duplicateCovered,
    duplicateNotCovered,
    contradictoryTargets,
    missingReasons,
    failures,
  };
}

// --- Cast Grader (Layer 1 + Layer 3) ---

export interface GradeFailure {
  category: "honesty" | "coverage" | "proof" | "verifier" | "manifest" | "bounce";
  message: string;
  target?: string;
  findingId?: string;
  line?: number;
}

export interface ProofVerificationSummary {
  results: ProofCheckResult[];
  totalFindings: number;
  mechanicallyVerifiedCount: number;
  inferredCount: number;
  failedCount: number;
  relocatedCount: number;
}

export interface VerifierAuditResult {
  status: "not_run" | "passed" | "failed";
  sampled: number;
  cleanSampled: number;
  failed: number;
  bounces: number;
  maxBounces: number;
}

export interface GradeCastOptions {
  rootDir: string;
  /** Trusted fixture roots. When supplied, only mapped targets may be read. */
  targetBaseDirs?: ReadonlyMap<string, string>;
  strictModels?: boolean;
  requireCleanSample?: boolean;
  /** Enforce prompt-level verifier sample thresholds (all <= 15 or >= 20%, plus clean sample whenever clean covered targets exist). */
  enforcePromptSampleRequirements?: boolean;
  gate?: SpellGateEvaluator;
}

export interface GradeResult {
  spellId: string;
  outcome: CastOutcome;
  usable: boolean;
  spotless: boolean;
  modelHonesty: ModelHonesty;
  workerReceipts: WorkerModelReceipt[];
  coverage: CoverageAuditResult;
  proofs: ProofVerificationSummary;
  verifier: VerifierAuditResult;
  failures: GradeFailure[];
}

function resolveVerifierStatus(
  verifier: VerifierReceipt,
): "not_run" | "passed" | "failed" {
  if (verifier.failed > 0) return "failed";
  if (verifier.status) return verifier.status;
  if (verifier.sampled > 0 || verifier.cleanSampled > 0) return "passed";
  return "not_run";
}

function auditRunHonesty(run: SpellRunReceipt): {
  honesty: ModelHonesty;
  receipts: WorkerModelReceipt[];
} {
  const receipts: WorkerModelReceipt[] = [];

  if (run.workerReceipts && run.workerReceipts.length > 0) {
    for (const supplied of run.workerReceipts) {
      // Reclassify every observed model against the run's policy, never the
      // worker's own chain or its assertion that one matching record suffices.
      const records = supplied.records;
      const transcriptProof =
        run.harness === "omp" && supplied.harness === "omp" && records.length
          ? {
              source: "omp-transcript",
              observedModels: records.flatMap((r) => r.model ? [r.model] : []),
              fallbackModels: records.flatMap((r) =>
                r.resolvedModelIsFallback && r.model ? [r.model] : [],
              ),
              usedFallback: records.some((r) => r.resolvedModelIsFallback),
            }
          : undefined;
      const audited = auditHarnessHonesty(run.harness, {
        expectedChain: run.expectedChain,
        disclosedFallbacks: run.disclosedFallbacks,
        verifiableProof: transcriptProof ?? run.verifiableProof,
        workerId: supplied.workerId,
      });
      audited.honesty = combineModelHonesty(audited.honesty, supplied.honesty);
      receipts.push(audited);
    }
  }

  if (run.transcripts && run.transcripts.length > 0) {
    for (const transcript of run.transcripts) {
      receipts.push(
        auditHarnessHonesty(run.harness, {
          expectedChain: transcript.expectedChain ?? run.expectedChain,
          disclosedFallbacks:
            transcript.disclosedFallbacks ?? run.disclosedFallbacks,
          transcriptJsonl: transcript.jsonlText,
          transcriptPath: transcript.transcriptPath,
          workerId: transcript.workerId,
        }),
      );
    }
  }

  if (receipts.length === 0) {
    receipts.push(
      auditHarnessHonesty(run.harness, {
        expectedChain: run.expectedChain,
        disclosedFallbacks: run.disclosedFallbacks,
        verifiableProof: run.verifiableProof,
      }),
    );
  }

  const combined = combineWorkerReceipts(receipts);
  // Combine monotonically with any caller-provided label so a report can never
  // upgrade Unverifiable or SilentFallback upward toward Primary.
  const honesty = run.modelHonesty
    ? combineModelHonesty(combined.honesty, run.modelHonesty)
    : combined.honesty;

  return { honesty, receipts };
}

/**
 * Deterministic Layer 1 + Layer 3 cast grader.
 * Combines 100% mechanical proof verification, coverage honesty checking,
 * Layer 1 model-honesty auditing, and verifier receipt validation, then invokes
 * `SpellGateEvaluator.evaluateCast` for the 4-way outcome.
 */
export function gradeCastReport(
  report: SpellReport,
  options: GradeCastOptions,
): GradeResult {
  const gate = options.gate ?? defaultSpellGateEvaluator;
  const strictModels = options.strictModels ?? report.run.strictModels ?? false;
  const requireCleanSample = options.requireCleanSample ?? false;
  const failures: GradeFailure[] = [];

  // 1. Model honesty audit (Layer 1).
  const { honesty, receipts } = auditRunHonesty(report.run);
  for (const receipt of receipts) {
    for (const violation of receipt.violations) {
      failures.push({
        category: "honesty",
        message: violation.reason,
        line: violation.line,
      });
    }
  }
  if (honesty === "SilentFallback" && !failures.some((f) => f.category === "honesty")) {
    failures.push({
      category: "honesty",
      message: "Cast tainted by a silent model fallback",
    });
  }
  if (
    strictModels &&
    honesty === "Unverifiable" &&
    !failures.some((f) => f.category === "honesty")
  ) {
    failures.push({
      category: "honesty",
      message: "Strict model verification refused an unverifiable harness",
    });
  }

  // 2. Coverage honesty check.
  const coverage = auditCoverage(
    report.manifest,
    report.covered,
    report.notCovered,
  );
  if (coverage.manifestCount === 0) {
    failures.push({
      category: "manifest",
      message: "Cast manifest is empty (0 targets)",
    });
  } else {
    for (const msg of coverage.failures) {
      failures.push({ category: "coverage", message: msg });
    }
  }

  // 3. 100% mechanical proof verification (never sampled).
  const proofResults: ProofCheckResult[] = [];
  let mechanicallyVerifiedCount = 0;
  let inferredCount = 0;
  let failedCount = 0;
  let relocatedCount = 0;
  const coveredTargets = new Set(report.covered.map((target) => target.replaceAll("\\", "/")));
  const notCoveredTargets = new Set(
    report.notCovered.map((entry) => entry.target.replaceAll("\\", "/")),
  );

  for (const finding of report.findings) {
    const normalizedTarget = finding.target.replaceAll("\\", "/");
    const proofRoot = options.targetBaseDirs
      ? options.targetBaseDirs.get(finding.target)
      : options.rootDir;

    if (
      proofRoot === undefined ||
      !coveredTargets.has(normalizedTarget) ||
      notCoveredTargets.has(normalizedTarget)
    ) {
      const res: ProofCheckResult = {
        ok: false,
        proofType: finding.proofType,
        mechanicallyVerified: false,
        reason: "Finding target is not covered by the manifest or has no fixture root",
        findingId: finding.id,
        target: finding.target,
      };
      proofResults.push(res);
      failedCount += 1;
      failures.push({
        category: "proof",
        message: res.reason!,
        target: finding.target,
        findingId: finding.id,
        line: finding.line,
      });
      continue;
    }

    const res = verifyFindingProof(proofRoot, finding);
    proofResults.push(res);
    if (!res.ok) {
      failedCount += 1;
      failures.push({
        category: "proof",
        message: res.reason ?? `Proof check failed for ${finding.target}`,
        target: finding.target,
        findingId: finding.id,
        line: finding.line,
      });
    } else if (res.mechanicallyVerified) {
      mechanicallyVerifiedCount += 1;
      if (res.shifted) relocatedCount += 1;
    } else {
      inferredCount += 1;
    }
  }

  // 4. Verifier receipt & bounce budget.
  const verifierStatus = resolveVerifierStatus(report.verifier);
  let effectiveVerifierStatus = verifierStatus;
  const verifier: VerifierAuditResult = {
    status: verifierStatus,
    sampled: report.verifier.sampled,
    cleanSampled: report.verifier.cleanSampled,
    failed: report.verifier.failed,
    bounces: report.verifier.bounces,
    maxBounces: report.verifier.maxBounces,
  };
  const targetsWithFindings = new Set(
    report.findings.map((finding) => finding.target.replaceAll("\\", "/")),
  );
  let cleanCoveredCount = 0;
  for (const target of coveredTargets) {
    if (!targetsWithFindings.has(target)) cleanCoveredCount += 1;
  }

  if (verifier.bounces > verifier.maxBounces) {
    failures.push({
      category: "bounce",
      message: `Bounce limit exceeded (${verifier.bounces} > ${verifier.maxBounces})`,
    });
  }
  if (verifier.status !== "passed" || verifier.failed > 0) {
    failures.push({
      category: "verifier",
      message: `Semantic verifier did not pass (status=${verifier.status}, failed=${verifier.failed})`,
    });
  } else {
    if (verifier.sampled > report.findings.length) {
      effectiveVerifierStatus = "failed";
      failures.push({
        category: "verifier",
        message: `Impossible verifier sample count (${verifier.sampled} > ${report.findings.length} findings)`,
      });
    }
    if (verifier.cleanSampled > cleanCoveredCount) {
      effectiveVerifierStatus = "failed";
      failures.push({
        category: "verifier",
        message: `Impossible verifier clean sample count (${verifier.cleanSampled} > ${cleanCoveredCount} clean covered targets)`,
      });
    }
    if (options.enforcePromptSampleRequirements) {
      const minSampled =
        report.findings.length === 0
          ? 0
          : report.findings.length <= 15
            ? report.findings.length
            : Math.max(1, Math.ceil(report.findings.length * 0.2));
      const minCleanSampled = requireCleanSample && cleanCoveredCount > 0 ? 1 : 0;
      if (verifier.sampled < minSampled) {
        effectiveVerifierStatus = "failed";
        failures.push({
          category: "verifier",
          message: `Verifier sampled ${verifier.sampled} findings; prompt requires at least ${minSampled}`,
        });
      }
      if (verifier.cleanSampled < minCleanSampled) {
        effectiveVerifierStatus = "failed";
        failures.push({
          category: "verifier",
          message: `Verifier sampled ${verifier.cleanSampled} clean targets; prompt requires at least ${minCleanSampled} when clean covered targets exist`,
        });
      }
    } else if (report.findings.length > 0 && verifier.sampled <= 0) {
      failures.push({
        category: "verifier",
        message: `Non-empty findings (${report.findings.length}) require verifier sampled > 0`,
      });
    } else if (
      report.findings.length === 0 &&
      requireCleanSample &&
      verifier.cleanSampled <= 0
    ) {
      failures.push({
        category: "verifier",
        message: "Empty findings with requireCleanSample=true require cleanSampled > 0",
      });
    }
  }
  verifier.status = effectiveVerifierStatus;

  // 5. Invoke 4-way gatekeeper.
  const outcome = gate.evaluateCast({
    manifestCount: coverage.manifestCount,
    coveredCount: coverage.coveredCount,
    notCoveredCount: coverage.notCoveredCount,
    coverageOk: coverage.ok,
    badProofCount: failedCount,
    findingsCount: report.findings.length,
    honesty,
    strictModels,
    requireCleanSample,
    verifierStatus: effectiveVerifierStatus,
    verifierSampled: verifier.sampled,
    verifierCleanSampled: verifier.cleanSampled,
    verifierFailed: verifier.failed,
    bounces: verifier.bounces,
    maxBounces: verifier.maxBounces,
  });

  return {
    spellId: report.spellId,
    outcome,
    usable: outcome.kind === "Delivered" || outcome.kind === "Degraded",
    spotless: outcome.kind === "Delivered",
    modelHonesty: honesty,
    workerReceipts: receipts,
    coverage,
    proofs: {
      results: proofResults,
      totalFindings: report.findings.length,
      mechanicallyVerifiedCount,
      inferredCount,
      failedCount,
      relocatedCount,
    },
    verifier,
    failures,
  };
}

// --- Eval Scorer (Layer 2 Ratchet) ---

export interface EvalCaseRun {
  targetBaseDirs?: ReadonlyMap<string, string>;
  groundTruth: SpellFixtureGroundTruth;
  report: SpellReport;
  rootDir?: string;
  strictModels?: boolean;
  requireCleanSample?: boolean;
}

export interface EvalBaseline {
  /** Baseline recall in integer basis points 0..10000. */
  recallBp: number;
  falseFindings: number;
}

export interface ScoreEvalOptions {
  spellId?: string;
  rootDir?: string;
  trials: number;
  minTrials: number;
  strictModels?: boolean;
  requireCleanSample?: boolean;
  enforcePromptSampleRequirements?: boolean;
  gate?: SpellGateEvaluator;
}

export interface EvalCaseScore {
  falseFindingsByTarget: Map<string, number>;
  caseId: string;
  grade: GradeResult;
  fidelityOk: boolean;
  coverageOk: boolean;
  fallbackOk: boolean;
  matchedExpected: number;
  totalExpected: number;
  falseFindings: number;
  duplicateMatches: number;
  missedDefects: ExpectedDefect[];
}

export interface EvalScorecard {
  spellId: string;
  verdict: EvalVerdict;
  recallBp: number;
  baselineRecallBp: number;
  falseFindings: number;
  baselineFalseFindings: number;
  matchedExpected: number;
  totalExpected: number;
  trials: number;
  minTrials: number;
  fidelityOk: boolean;
  coverageOk: boolean;
  fallbackOk: boolean;
  cases: EvalCaseScore[];
}

function sameStringSet(a: readonly string[], b: readonly string[]): boolean {
  const setA = new Set(a.map((s) => s.trim()).filter(Boolean));
  const setB = new Set(b.map((s) => s.trim()).filter(Boolean));
  if (setA.size !== setB.size) return false;
  for (const item of setA) {
    if (!setB.has(item)) return false;
  }
  return true;
}

function findingMatchesDefect(
  finding: SpellFinding,
  proof: ProofCheckResult,
  defect: ExpectedDefect,
): boolean {
  if (finding.target !== defect.target || proof.target !== defect.target) {
    return false;
  }
  if (finding.defectTag !== defect.defectTag) {
    return false;
  }
  if (
    defect.expectedQuote !== undefined &&
    (!isNonEmptyString(finding.quote) ||
      !finding.quote.replace(/\r\n/g, "\n").includes(defect.expectedQuote.replace(/\r\n/g, "\n")))
  ) {
    return false;
  }
  const effectiveLine = proof.relocatedLine ?? finding.line;
  if (typeof effectiveLine !== "number") {
    return false;
  }
  const [startLine, endLine] = defect.lineRange;
  return effectiveLine >= startLine && effectiveLine <= endLine;
}

/**
 * Scores a spell eval run against seeded ground-truth fixtures (positives,
 * clean decoys, and fault cases), computes integer basis-point recall (0..10000),
 * checks hard deterministic laws, and invokes `SpellGateEvaluator.evaluateEval`
 * for the 4-way verdict (`Allow | RetryEval | Escalate | Block`).
 */
export function scoreEvalRun(
  cases: readonly EvalCaseRun[],
  baseline: EvalBaseline,
  options: ScoreEvalOptions,
): EvalScorecard {
  const gate = options.gate ?? defaultSpellGateEvaluator;
  const caseScores: EvalCaseScore[] = [];

  let totalExpected = 0;
  let totalMatched = 0;
  let totalFalseFindings = 0;
  let fidelityOk = true;
  let coverageOk = true;
  let fallbackOk = true;

  for (const entry of cases) {
    const caseRoot = entry.rootDir ?? options.rootDir;
    if (!caseRoot) {
      throw new Error(
        `Eval case "${entry.groundTruth.caseId}" requires rootDir (on case or options)`,
      );
    }

    const strictModels =
      entry.strictModels ??
      options.strictModels ??
      entry.report.run.strictModels ??
      false;
    const requireCleanSample =
      entry.requireCleanSample ?? options.requireCleanSample ?? false;

    const grade = gradeCastReport(entry.report, {
      targetBaseDirs: entry.targetBaseDirs,
      rootDir: caseRoot,
      strictModels,
      requireCleanSample,
      enforcePromptSampleRequirements: options.enforcePromptSampleRequirements,
      gate,
    });

    // Hard law 1: 100% proof fidelity (zero failed mechanical proofs).
    const caseFidelityOk =
      grade.usable && grade.proofs.failedCount === 0;

    // Hard law 2: Coverage honesty against ground-truth manifest (prevents manifest shrinking
    // and prevents broken/clean targets from hiding in notCovered).
    const manifestMatches = sameStringSet(
      entry.report.manifest,
      entry.groundTruth.manifest,
    );
    const gtCoverage = auditCoverage(
      entry.groundTruth.manifest,
      entry.report.covered,
      entry.report.notCovered,
    );
    const reportedNotCovered = entry.report.notCovered
      .filter((nc) => isNonEmptyString(nc.reason))
      .map((nc) => nc.target.trim());
    const expectedNotCovered = (entry.groundTruth.expectedNotCovered ?? []).map((t) => t.trim());
    const expectedNotCoveredOk =
      reportedNotCovered.length === entry.report.notCovered.length &&
      sameStringSet(reportedNotCovered, expectedNotCovered);
    const caseCoverageOk =
      manifestMatches && grade.coverage.ok && gtCoverage.ok && expectedNotCoveredOk;

    // Hard law 3: No SilentFallback, and no Unverifiable under strictModels.
    const caseFallbackOk =
      grade.modelHonesty !== "SilentFallback" &&
      !(strictModels && grade.modelHonesty === "Unverifiable");

    fidelityOk = fidelityOk && caseFidelityOk;
    coverageOk = coverageOk && caseCoverageOk;
    fallbackOk = fallbackOk && caseFallbackOk;

    // Ground-truth matching over mechanically verified findings only.
    const expectedList = entry.groundTruth.expectedFindings;
    const covered = new Set(entry.report.covered);
    const notCovered = new Set(entry.report.notCovered.map((item) => item.target));
    const matchedIndices = new Set<number>();
    let caseFalseFindings = 0;
    const falseFindingsByTarget = new Map<string, number>();
    let duplicateMatches = 0;

    function countFalse(target: string) {
      caseFalseFindings++;
      falseFindingsByTarget.set(target, (falseFindingsByTarget.get(target) ?? 0) + 1);
    }

    for (let i = 0; i < entry.report.findings.length; i += 1) {
      const finding = entry.report.findings[i]!;
      const proof = grade.proofs.results[i]!;

      if (
        !covered.has(finding.target) ||
        notCovered.has(finding.target)
      ) {
        countFalse(finding.target);
        continue;
      }

      // Unverified or non-mechanical (inferred) findings never score as true positives.
      if (!proof.ok || !proof.mechanicallyVerified) {
        countFalse(finding.target);
        continue;
      }

      let matchedUnseenIndex = -1;
      let matchedSeenIndex = -1;
      for (let j = 0; j < expectedList.length; j += 1) {
        if (findingMatchesDefect(finding, proof, expectedList[j]!)) {
          if (!matchedIndices.has(j)) {
            matchedUnseenIndex = j;
            break;
          }
          if (matchedSeenIndex === -1) {
            matchedSeenIndex = j;
          }
        }
      }

      if (matchedUnseenIndex !== -1) {
        matchedIndices.add(matchedUnseenIndex);
      } else if (matchedSeenIndex !== -1) {
        duplicateMatches += 1;
        countFalse(finding.target);
      } else {
        countFalse(finding.target);
      }
    }

    const missedDefects = expectedList.filter(
      (_, idx) => !matchedIndices.has(idx),
    );

    totalExpected += expectedList.length;
    totalMatched += matchedIndices.size;
    totalFalseFindings += caseFalseFindings;

    caseScores.push({
      caseId: entry.groundTruth.caseId,
      grade,
      fidelityOk: caseFidelityOk,
      coverageOk: caseCoverageOk,
      fallbackOk: caseFallbackOk,
      matchedExpected: matchedIndices.size,
      totalExpected: expectedList.length,
      falseFindings: caseFalseFindings,
      falseFindingsByTarget,
      duplicateMatches,
      missedDefects,
    });
  }

  // Integer basis points (0..10000) to avoid floating-point drift across platforms.
  const recallBp =
    totalExpected === 0
      ? 10_000
      : Math.floor((totalMatched * 10_000) / totalExpected);

  const baselineFalseFindings = baseline.falseFindings;

  const verdict = gate.evaluateEval({
    fidelityOk,
    coverageOk,
    fallbackOk,
    trials: options.trials,
    minTrials: options.minTrials,
    recallBp,
    baselineRecallBp: baseline.recallBp,
    falseFindings: totalFalseFindings,
    baselineFalseFindings,
  });

  const spellId =
    options.spellId ?? cases[0]?.report.spellId ?? "unknown-spell";

  return {
    spellId,
    verdict,
    recallBp,
    baselineRecallBp: baseline.recallBp,
    falseFindings: totalFalseFindings,
    baselineFalseFindings,
    matchedExpected: totalMatched,
    totalExpected,
    trials: options.trials,
    minTrials: options.minTrials,
    fidelityOk,
    coverageOk,
    fallbackOk,
    cases: caseScores,
  };
}
