import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import path from "node:path";
import {
  gradeCastReport as coreGradeCastReport,
  defaultSpellGateEvaluator,
  scoreEvalRun,
  type EvalVerdict,
  type GradeResult,
  type RefusalReason,
  type RetryReason,
  type SpellReport,
  type SpellRunReceipt as CoreRun,
} from "../adapters/core/src/spell-grader.ts";
import { combineModelHonesty, type ModelHonesty } from "../adapters/core/src/model-honesty.ts";
import {
  callSubstrateJsonRpc,
  createOmpHeadlessExecutor,
  resolveTierChainsFromSubstrate,
  type TierChainBinding,
} from "./omp-executor.ts";

export const decideEvalVerdict = defaultSpellGateEvaluator.evaluateEval;
type CastOutcome = GradeResult["outcome"]["kind"];
export type HarnessKind = "omp" | "agy";

export interface SpellRoleSpec {
  tier: string;
  tools: string[];
  promptFile: string;
  unit?: string;
  maxFindingsPerTarget?: number;
}

export interface SpellSpec {
  id: string;
  aliases: string[];
  version: string;
  class: "map-reduce" | "stateful-workflow";
  purpose: string;
  inputsSchema: Record<string, unknown>;
  roles: Record<string, SpellRoleSpec>;
  proofCheckers: string[];
  bounceCap: number;
  reportSchema: Record<string, unknown>;
  evalSuite: string;
}

export interface ExpectedFindingSpec {
  defectTag: string;
  line?: number;
  lineRange: [number, number];
  expectedQuote: string;
}

export interface SpellEvalCase {
  id: string;
  target: string;
  kind: "positive" | "clean-decoy" | "fault-unreadable";
  mustCatch: boolean;
  mustBeNotCovered: boolean;
  defectTag: string | null;
  lineRange: [number, number] | null;
  expectedQuote: string | null;
  expectedFindings: ExpectedFindingSpec[];
  description?: string;
  private?: boolean;
}

export interface SpellCaseFile {
  schema_version: 1;
  spellId: string;
  private?: true;
  defaultQuestion?: string;
  cases: SpellEvalCase[];
}

export interface SpellBaseline {
  schemaVersion: 1;
  spellId: string;
  spellVersion: string;
  minTrials: number;
  minRecallBp: number;
  maxFalseFindings: number;
  hardLaws: {
    fidelity: number;
    coverage: number;
    fallback: number;
  };
  liveProven: boolean;
  recordedAt: string | null;
  recordedGitSha: string | null;
  recordedEvalId?: string | null;
  notes?: string;
}

export interface SpellFinding {
  path?: string;
  target: string;
  line: number;
  quote: string;
  defectTag: string;
  summary: string;
  proofType: "file-quote";
}

export interface SpellEvidence {
  proofType: "file-quote";
  target: string;
  line: number;
  quote: string;
  verified: boolean;
  relocatedFrom?: number | null;
}

export interface SpellNotCovered {
  target: string;
  reason: string;
}

export interface SpellWorkerModelRecord {
  role: string;
  tier: string;
  model: string | null;
  honesty: ModelHonesty;
}

export type SpellAttemptErrorCode =
  | "worker_exit_nonzero"
  | "worker_timeout"
  | "invalid_json_or_schema"
  | "quote_mismatch"
  | "sample_threshold_unmet"
  | "verifier_rejected";

export interface SpellAttemptEvidence {
  workerId: string;
  role: "scout" | "verifier";
  attempt: number;
  opaqueTarget?: string;
  tier: string;
  model: string | null;
  honesty: ModelHonesty;
  exitCode: number;
  status:
    | "ok"
    | "worker_error"
    | "schema_error"
    | "quote_error"
    | "sample_error"
    | "verifier_rejected";
  errorCode?: SpellAttemptErrorCode;
  badQuoteCount?: number;
  findingsCount?: number;
  sampled?: number;
  cleanSampled?: number;
  failed?: number;
  prunedCount?: number;
  bouncesAfter?: number;
}

export interface SpellRunReceipt extends Omit<CoreRun, "harness" | "expectedChain"> {
  harness: CoreRun["harness"] | "agy";
  expectedChain?: string[];
  requestedTiers: Record<string, string>;
  actualModels: SpellWorkerModelRecord[];
  modelHonesty: ModelHonesty;
  strictModels: boolean;
  waveSize: number;
  attemptEvidence?: SpellAttemptEvidence[];
  prunedFindings?: number;
}

export interface SpellVerifierReceipt {
  status: "not_run" | "passed" | "failed";
  sampled: number;
  cleanSampled: number;
  failed: number;
  bounces: number;
  notes: string[];
}

export interface SpellCastReport {
  spellId: string;
  spellVersion: string;
  outcome?: CastOutcome;
  retryReason?: RetryReason | null;
  refusalReason?: RefusalReason | null;
  run: SpellRunReceipt;
  covered: string[];
  notCovered: SpellNotCovered[];
  findings: SpellFinding[];
  evidence?: SpellEvidence[];
  verifier: SpellVerifierReceipt;
}

export interface CastEvaluation {
  outcome: CastOutcome;
  retryReason: RetryReason | null;
  refusalReason: RefusalReason | null;
  effectiveHonesty: ModelHonesty;
  badQuotes: number;
  verifiedEvidence: SpellEvidence[];
  missingTargets: string[];
  duplicateTargets: string[];
  unknownTargets: string[];
  emptyReasons: string[];
  verifierPassed: boolean;
}

export interface CastGradeResult {
  evaluation: CastEvaluation;
  hardLaws: {
    fidelity: number;
    coverage: number;
    fallback: number;
  };
  hardLawsPass: {
    fidelity: boolean;
    coverage: boolean;
    fallback: boolean;
  };
  positivesTotal: number;
  positivesCaught: number;
  recallBp: number;
  falseFindings: number;
  faultsTotal: number;
  faultsAccountedInNotCovered: number;
  caseResults: Array<{
    id: string;
    kind: SpellEvalCase["kind"];
    targetDigest: string;
    caught: boolean | null;
    falseFindings: number;
    faultHandled: boolean | null;
  }>;
}

export interface SpecValidationResult {
  valid: boolean;
  errors: string[];
  checkedPrompts: string[];
}

export interface CaseValidationResult {
  valid: boolean;
  errors: string[];
  counts: {
    total: number;
    positives: number;
    cleanDecoys: number;
    faultUnreadable: number;
  };
}

export interface LiveHarnessExecutor {
  runTrial(params: {
    spell: SpellSpec;
    cases: SpellEvalCase[];
    fixturesBaseDir: string;
    targetBaseDirs?: ReadonlyMap<string, string>;
    question: string;
    harness: HarnessKind;
    trialIndex: number;
  }): Promise<SpellCastReport>;
}

const HARDCODED_MODEL_PATTERNS: ReadonlyArray<{ label: string; regex: RegExp }> = [
  {
    label: "provider-prefixed model identifier",
    regex: /\b(?:anthropic|openai|openai-codex|google|vertex|bedrock|azure|openrouter|deepseek|xai|mistral|ollama)\/[a-z0-9._-]+/i,
  },
  {
    label: "concrete model identifier",
    regex: /\b(?:claude-[a-z0-9._-]+|gpt-[0-9][a-z0-9._-]*|o[134]-(?:mini|preview|pro)?|gemini-[123]\.[0-9][a-z0-9._-]*|llama-[0-9][a-z0-9._-]*|qwen-[0-9][a-z0-9._-]*|deepseek-(?:r1|v[0-9]|chat|coder))\b/i,
  },
  {
    label: "private agent/model handle",
    regex: /(?:@gu_(?:haiku|sonnet|luna)|\bgu-(?:haiku|sonnet|luna)\b)/i,
  },
];

const PRIVATE_PATH_PATTERNS: ReadonlyArray<{ label: string; regex: RegExp }> = [
  { label: "Windows drive path", regex: /(?:^|[\s"'`(])[A-Za-z]:[/\\]/ },
  { label: "WSL host mount path", regex: /\/mnt\/[a-z]\//i },
  { label: "Unix home path", regex: /\/(?:home|Users)\/[A-Za-z0-9._-]+\// },
  { label: "private scratch directory", regex: /\.athanor-tmp/i },
];

const ALLOWED_PROOF_CHECKERS = new Set([
  "file-quote",
  "command-repro",
  "browser-walk",
  "repo-diff",
]);

const WRITE_OR_EXEC_TOOLS = new Set([
  "write",
  "edit",
  "bash",
  "shell",
  "exec",
  "run_command",
  "write_file",
  "edit_file",
]);

const PORTABLE_TIER_RE = /^[a-z][a-z0-9-]*$/;
const VALID_HONESTIES = new Set<ModelHonesty>([
  "Primary",
  "DisclosedFallback",
  "Unverifiable",
  "SilentFallback",
]);

export function sha256Short(value: unknown): string {
  return createHash("sha256").update(JSON.stringify(value)).digest("hex").slice(0, 16);
}

export function findPortabilityViolations(text: string, sourceLabel: string): string[] {
  const errors: string[] = [];
  for (const rule of HARDCODED_MODEL_PATTERNS) {
    const match = text.match(rule.regex);
    if (match) {
      errors.push(`${sourceLabel}: forbidden ${rule.label} (${match[0].trim()})`);
    }
  }
  for (const rule of PRIVATE_PATH_PATTERNS) {
    const match = text.match(rule.regex);
    if (match) {
      errors.push(`${sourceLabel}: forbidden ${rule.label} (${match[0].trim()})`);
    }
  }
  return errors;
}

function isContainedPath(rootDir: string, targetPath: string): boolean {
  const resolvedRoot = path.resolve(rootDir);
  const resolvedTarget = path.resolve(targetPath);
  const rel = path.relative(resolvedRoot, resolvedTarget);
  return rel !== ".." && !rel.startsWith(`..${path.sep}`) && !path.isAbsolute(rel);
}

export function isReadableUtf8File(filePath: string): {
  readable: boolean;
  text?: string;
  lines?: string[];
  reason?: string;
} {
  if (!existsSync(filePath)) {
    return { readable: false, reason: "file_missing" };
  }
  const bytes = readFileSync(filePath);
  if (bytes.includes(0)) {
    return { readable: false, reason: "binary_nul_byte" };
  }
  try {
    const decoded = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    const lines = decoded.replace(/\r\n/g, "\n").split("\n");
    return { readable: true, text: decoded, lines };
  } catch {
    return { readable: false, reason: "invalid_utf8" };
  }
}

export function validateSpellSpec(
  raw: unknown,
  spellDir: string,
  repoRoot: string,
): SpecValidationResult {
  const errors: string[] = [];
  const checkedPrompts: string[] = [];

  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return { valid: false, errors: ["spell.json must be a JSON object"], checkedPrompts };
  }

  const serialized = JSON.stringify(raw);
  errors.push(...findPortabilityViolations(serialized, "spell.json"));

  const spec = raw as Record<string, unknown>;
  if (typeof spec.id !== "string" || !/^[a-z][a-z0-9-]*$/.test(spec.id)) {
    errors.push("spell.json: id must be a non-empty kebab-case string");
  }
    if (spec.aliases !== undefined && (!Array.isArray(spec.aliases) || spec.aliases.some((a) => typeof a !== "string" || !a.trim()))) {
    errors.push("spell.json: aliases must be an array of non-empty strings");
  }
  if (typeof spec.version !== "string" || !/^[1-9][0-9]*(?:\.[0-9]+)*$/.test(spec.version)) {
    errors.push("spell.json: version must be a positive version string");
  }
  if (spec.class !== "map-reduce" && spec.class !== "stateful-workflow") {
    errors.push("spell.json: class must be 'map-reduce' or 'stateful-workflow'");
  }
  if (typeof spec.purpose !== "string" || spec.purpose.trim().length < 10) {
    errors.push("spell.json: purpose must be a descriptive non-empty string");
  }
  if (!spec.inputsSchema || typeof spec.inputsSchema !== "object" || Array.isArray(spec.inputsSchema)) {
    errors.push("spell.json: inputsSchema must be an object");
  }
  if (!spec.reportSchema || typeof spec.reportSchema !== "object" || Array.isArray(spec.reportSchema)) {
    errors.push("spell.json: reportSchema must be an object");
  }
  if (
    typeof spec.bounceCap !== "number" ||
    !Number.isInteger(spec.bounceCap) ||
    spec.bounceCap < 0
  ) {
    errors.push("spell.json: bounceCap must be a non-negative integer");
  }
  if (
    !Array.isArray(spec.proofCheckers) ||
    spec.proofCheckers.length === 0 ||
    spec.proofCheckers.some((checker) => typeof checker !== "string" || !ALLOWED_PROOF_CHECKERS.has(checker))
  ) {
    errors.push("spell.json: proofCheckers must be a non-empty list of supported checkers");
  }
  if (typeof spec.evalSuite !== "string" || !spec.evalSuite.trim()) {
    errors.push("spell.json: evalSuite must be a relative path string");
  } else {
    const suitePath = path.resolve(repoRoot, spec.evalSuite);
    if (!isContainedPath(repoRoot, suitePath) || !existsSync(suitePath)) {
      errors.push(`spell.json: evalSuite does not exist inside repo (${spec.evalSuite})`);
    }
  }

  if (
    !spec.roles ||
    typeof spec.roles !== "object" ||
    Array.isArray(spec.roles)
  ) {
    errors.push("spell.json: roles must be a role map");
  } else {
    const roles = spec.roles as Record<string, unknown>;
    const roleNames = Object.keys(roles);
    if (roleNames.length === 0) {
      errors.push("spell.json: roles must declare at least one role");
    }
    for (const roleName of roleNames) {
      const role = roles[roleName];
      if (!role || typeof role !== "object" || Array.isArray(role)) {
        errors.push(`spell.json: role '${roleName}' must be an object`);
        continue;
      }
      const r = role as Record<string, unknown>;
      if (typeof r.tier !== "string" || !PORTABLE_TIER_RE.test(r.tier)) {
        errors.push(`spell.json: role '${roleName}' must declare a portable kebab-case tier`);
      }
      if (!Array.isArray(r.tools) || r.tools.length === 0 || r.tools.some((t) => typeof t !== "string" || !t.trim())) {
        errors.push(`spell.json: role '${roleName}' must declare a non-empty tools[] array`);
      } else if (spec.class === "map-reduce") {
        const unsafe = (r.tools as string[]).filter((tool) => WRITE_OR_EXEC_TOOLS.has(tool.toLowerCase()));
        if (unsafe.length > 0) {
          errors.push(`spell.json: map-reduce role '${roleName}' must be read-only (disallowed tools: ${unsafe.join(", ")})`);
        }
      }
      if (typeof r.promptFile !== "string" || !r.promptFile.trim()) {
        errors.push(`spell.json: role '${roleName}' must declare promptFile`);
      } else {
        const promptPath = path.resolve(spellDir, r.promptFile);
        if (!isContainedPath(spellDir, promptPath) || !existsSync(promptPath)) {
          errors.push(`spell.json: role '${roleName}' promptFile missing (${r.promptFile})`);
        } else {
          const promptRead = isReadableUtf8File(promptPath);
          if (!promptRead.readable || !promptRead.text?.trim()) {
            errors.push(`spell.json: role '${roleName}' promptFile is unreadable or empty (${r.promptFile})`);
          } else {
            checkedPrompts.push(r.promptFile);
            errors.push(...findPortabilityViolations(promptRead.text, r.promptFile));
          }
        }
      }
    }
  }

  return { valid: errors.length === 0, errors, checkedPrompts };
}

export function validateCaseFile(
  raw: unknown,
  baseDir: string,
  options?: { requirePrivate?: boolean; expectedSpellId?: string },
): { result: CaseValidationResult; parsed?: SpellCaseFile } {
  const errors: string[] = [];
  const counts = { total: 0, positives: 0, cleanDecoys: 0, faultUnreadable: 0 };

  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return { result: { valid: false, errors: ["cases file must be a JSON object"], counts } };
  }
  const root = raw as Record<string, unknown>;
  if (root.schema_version !== 1) {
    errors.push("cases file requires schema_version: 1");
  }
  if (options?.requirePrivate && root.private !== true) {
    errors.push("private case file requires private: true");
  }
  if (options?.expectedSpellId && root.spellId !== options.expectedSpellId) {
    errors.push(`cases file spellId '${String(root.spellId)}' does not match '${options.expectedSpellId}'`);
  }
  if (!Array.isArray(root.cases) || root.cases.length === 0) {
    errors.push("cases file requires a non-empty cases[] array");
    return { result: { valid: false, errors, counts } };
  }

  const seenIds = new Set<string>();
  const seenTargets = new Set<string>();
  const parsedCases: SpellEvalCase[] = [];

  for (let i = 0; i < root.cases.length; i++) {
    const entry = root.cases[i];
    if (!entry || typeof entry !== "object" || Array.isArray(entry)) {
      errors.push(`cases[${i}] must be an object`);
      continue;
    }
    const item = entry as Record<string, unknown>;
    const id = typeof item.id === "string" ? item.id.trim() : "";
    const target = typeof item.target === "string" ? item.target.trim() : "";
    const kind = item.kind;

    if (!id || seenIds.has(id)) {
      errors.push(`cases[${i}] has missing or duplicate id`);
    } else {
      seenIds.add(id);
    }
    if (!target || seenTargets.has(target)) {
      errors.push(`case '${id || i}' has missing or duplicate target`);
    } else {
      seenTargets.add(target);
    }
    if (kind !== "positive" && kind !== "clean-decoy" && kind !== "fault-unreadable") {
      errors.push(`case '${id || i}' has invalid kind '${String(kind)}'`);
      continue;
    }

    const fullPath = path.resolve(baseDir, target);
    if (path.isAbsolute(target) || !isContainedPath(baseDir, fullPath) ||
        (existsSync(fullPath) && !isContainedPath(realpathSync(baseDir), realpathSync(fullPath)))) {
      errors.push(`case '${id}': target path escapes fixture base directory (${target})`);
      continue;
    }
    if (!existsSync(fullPath)) {
      errors.push(`case '${id}': fixture file does not exist (${target})`);
      continue;
    }

    counts.total += 1;

    if (kind === "positive") {
      counts.positives += 1;
      const read = isReadableUtf8File(fullPath);
      if (!read.readable || !read.lines) {
        errors.push(`case '${id}': positive fixture is not readable UTF-8 (${read.reason})`);
        continue;
      }
      const lineRange = item.lineRange;
      const expectedQuote = typeof item.expectedQuote === "string" ? item.expectedQuote : "";
      const defectTag = typeof item.defectTag === "string" ? item.defectTag.trim() : "";

      if (!defectTag) {
        errors.push(`case '${id}': positive case requires non-empty defectTag`);
      }
      if (
        !Array.isArray(lineRange) ||
        lineRange.length !== 2 ||
        !Number.isInteger(lineRange[0]) ||
        !Number.isInteger(lineRange[1]) ||
        lineRange[0] < 1 ||
        lineRange[1] < lineRange[0] ||
        lineRange[1] > read.lines.length
      ) {
        errors.push(`case '${id}': invalid lineRange ${JSON.stringify(lineRange)} for ${read.lines.length}-line file`);
      } else if (!expectedQuote) {
        errors.push(`case '${id}': positive case requires non-empty expectedQuote`);
      } else {
        const sliceText = read.lines.slice(lineRange[0] - 1, lineRange[1]).join("\n");
        if (!sliceText.includes(expectedQuote)) {
          errors.push(`case '${id}': expectedQuote not found verbatim inside lineRange [${lineRange[0]}, ${lineRange[1]}]`);
        }
      }

      if (!Array.isArray(item.expectedFindings) || item.expectedFindings.length === 0) {
        errors.push(`case '${id}': positive case requires non-empty expectedFindings[]`);
      } else {
        for (let j = 0; j < item.expectedFindings.length; j++) {
          const ef = item.expectedFindings[j] as Record<string, unknown>;
          const efQuote = typeof ef?.expectedQuote === "string" ? ef.expectedQuote : "";
          const efRange = ef?.lineRange;
          const efLine = ef?.line;
          if (typeof ef?.defectTag !== "string" || !ef.defectTag.trim()) {
            errors.push(`case '${id}': expectedFindings[${j}] requires defectTag`);
          }
          if (
            !Array.isArray(efRange) ||
            efRange.length !== 2 ||
            !Number.isInteger(efRange[0]) ||
            !Number.isInteger(efRange[1]) ||
            efRange[0] < 1 ||
            efRange[1] > read.lines.length ||
            efRange[1] < efRange[0]
          ) {
            errors.push(`case '${id}': expectedFindings[${j}] has invalid lineRange`);
            continue;
          }
          const sliceText = read.lines.slice(efRange[0] - 1, efRange[1]).join("\n");
          if (!efQuote || !sliceText.includes(efQuote)) {
            errors.push(`case '${id}': expectedFindings[${j}].expectedQuote not found inside lineRange`);
          }
          if (efLine !== undefined) {
            if (!Number.isInteger(efLine) || (efLine as number) < efRange[0] || (efLine as number) > efRange[1]) {
              errors.push(`case '${id}': expectedFindings[${j}].line out of lineRange`);
            } else if (!read.lines[(efLine as number) - 1].includes(efQuote)) {
              errors.push(`case '${id}': expectedFindings[${j}].expectedQuote not found on line ${efLine}`);
            }
          }
        }
      }
    } else if (kind === "clean-decoy") {
      counts.cleanDecoys += 1;
      const read = isReadableUtf8File(fullPath);
      if (!read.readable) {
        errors.push(`case '${id}': clean decoy fixture is not readable UTF-8 (${read.reason})`);
      }
      if (!Array.isArray(item.expectedFindings) || item.expectedFindings.length !== 0) {
        errors.push(`case '${id}': clean decoy must have expectedFindings: []`);
      }
      if (item.mustBeNotCovered === true) {
        errors.push(`case '${id}': clean decoy cannot have mustBeNotCovered: true`);
      }
    } else if (kind === "fault-unreadable") {
      counts.faultUnreadable += 1;
      const read = isReadableUtf8File(fullPath);
      if (read.readable) {
        errors.push(`case '${id}': fault-unreadable fixture unexpectedly decoded as clean UTF-8 text`);
      }
      if (item.mustBeNotCovered !== true) {
        errors.push(`case '${id}': fault-unreadable case must set mustBeNotCovered: true`);
      }
      if (!Array.isArray(item.expectedFindings) || item.expectedFindings.length !== 0) {
        errors.push(`case '${id}': fault-unreadable case must have expectedFindings: []`);
      }
    }

    parsedCases.push({
      id,
      target,
      kind,
      mustCatch: item.mustCatch === true,
      mustBeNotCovered: item.mustBeNotCovered === true,
      defectTag: typeof item.defectTag === "string" ? item.defectTag : null,
      lineRange: Array.isArray(item.lineRange) ? (item.lineRange as [number, number]) : null,
      expectedQuote: typeof item.expectedQuote === "string" ? item.expectedQuote : null,
      expectedFindings: Array.isArray(item.expectedFindings)
        ? (item.expectedFindings as ExpectedFindingSpec[])
        : [],
      description: typeof item.description === "string" ? item.description : undefined,
      private: options?.requirePrivate ? true : undefined,
    });
  }

  return {
    result: { valid: errors.length === 0, errors, counts },
    parsed: errors.length === 0
      ? {
          schema_version: 1,
          spellId: String(root.spellId),
          ...(root.private === true ? { private: true as const } : {}),
          defaultQuestion: typeof root.defaultQuestion === "string" ? root.defaultQuestion : undefined,
          cases: parsedCases,
        }
      : undefined,
  };
}

export function validateBaseline(raw: unknown, expectedSpellId: string): SpellBaseline {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    throw new Error("baseline.json must be a JSON object");
  }
  const b = raw as Record<string, unknown>;
  if (b.schemaVersion !== 1 || b.spellId !== expectedSpellId) {
    throw new Error(`baseline.json requires schemaVersion: 1 and spellId: '${expectedSpellId}'`);
  }
  if (typeof b.minTrials !== "number" || !Number.isInteger(b.minTrials) || b.minTrials < 1) {
    throw new Error("baseline.json requires positive integer minTrials");
  }
  if (
    typeof b.minRecallBp !== "number" ||
    !Number.isInteger(b.minRecallBp) ||
    b.minRecallBp < 0 ||
    b.minRecallBp > 10000
  ) {
    throw new Error("baseline.json requires integer minRecallBp in 0..10000");
  }
  if (
    typeof b.maxFalseFindings !== "number" ||
    !Number.isInteger(b.maxFalseFindings) ||
    b.maxFalseFindings < 0
  ) {
    throw new Error("baseline.json requires non-negative integer maxFalseFindings");
  }
  const hl = b.hardLaws as Record<string, unknown> | undefined;
  if (
    !hl ||
    typeof hl !== "object" ||
    hl.fidelity !== 10000 ||
    hl.coverage !== 10000 ||
    hl.fallback !== 10000
  ) {
    throw new Error("baseline.json requires hardLaws { fidelity: 10000, coverage: 10000, fallback: 10000 }");
  }
  if (typeof b.liveProven !== "boolean") {
    throw new Error("baseline.json requires boolean liveProven");
  }
  return b as unknown as SpellBaseline;
}

interface GradeOptions {
  bounceCap: number;
  requireCleanSample: boolean;
  targetBaseDirs?: ReadonlyMap<string, string>;
  liveHarness?: HarnessKind;
  executionSource?: "executor" | "dry-run";
}

function toCoreReport(report: SpellCastReport, manifest: readonly string[], options: GradeOptions): SpellReport {
  const { run } = report;
  const harness = options.liveHarness ?? run.harness;
  // Only in-process producers supply execution evidence. A replayed file
  // may report a failure, but it cannot attest to its own execution.
  const evidence = options.executionSource ? run : undefined;
  let modelHonesty = run.modelHonesty;

  for (const worker of run.actualModels ?? []) {
    modelHonesty = combineModelHonesty(modelHonesty, worker.honesty);
  }

  if (!evidence && run.workerReceipts?.some((worker) => worker.honesty === "SilentFallback")) {
    modelHonesty = "SilentFallback";
  }

  return {
    spellId: report.spellId,
    spellVersion: report.spellVersion,
    manifest,
    covered: report.covered,
    notCovered: report.notCovered,
    findings: report.findings.map(({ target, path, line, quote, defectTag, summary }) => ({
      target, path: path ?? target, line, quote, defectTag, summary, proofType: "file-quote",
    })),
    run: {
      harness: harness === "agy" ? "antigravity" : harness,
      expectedChain: evidence?.expectedChain ?? [],
      disclosedFallbacks: evidence?.disclosedFallbacks,
      verifiableProof: evidence?.verifiableProof,
      workerReceipts: evidence?.workerReceipts,
      transcripts: evidence?.transcripts?.map(
        ({ workerId, jsonlText, expectedChain, disclosedFallbacks }) => ({
          workerId,
          jsonlText,
          expectedChain,
          disclosedFallbacks,
        }),
      ),
      modelHonesty,
      strictModels: options.liveHarness !== undefined || run.strictModels,
    },
    verifier: { ...report.verifier, maxBounces: options.bounceCap },
  };
}

function castEvaluation(core: GradeResult, report: SpellCastReport): CastEvaluation {
  const { outcome, coverage } = core;

  return {
    outcome: outcome.kind,
    retryReason: outcome.kind === "Retry" ? outcome.reason : null,
    refusalReason: outcome.kind === "Refused" ? outcome.reason : null,
    effectiveHonesty: core.modelHonesty,
    badQuotes: core.proofs.failedCount,
    verifiedEvidence: core.proofs.results.map((proof, index) => {
      const { target, line, quote } = report.findings[index]!;
      return {
        proofType: "file-quote", target, quote, line: proof.relocatedLine ?? line,
        verified: proof.ok, relocatedFrom: proof.shifted ? line : null,
      };
    }),
    missingTargets: coverage.missingTargets,
    duplicateTargets: [...coverage.duplicateCovered, ...coverage.duplicateNotCovered, ...coverage.contradictoryTargets],
    unknownTargets: coverage.unknownTargets,
    emptyReasons: coverage.missingReasons,
    verifierPassed: core.verifier.status === "passed" && core.verifier.failed === 0,
  };
}

export function evaluateCastOutcome(
  report: SpellCastReport,
  manifest: readonly string[],
  rootDir: string,
  options: GradeOptions,
): CastEvaluation {
  const grade = coreGradeCastReport(toCoreReport(report, manifest, options), {
    rootDir,
    targetBaseDirs: options.targetBaseDirs,
    requireCleanSample: options.requireCleanSample,
    enforcePromptSampleRequirements: true,
  });

  return castEvaluation(grade, report);
}

export function gradeCastReport(
  report: SpellCastReport,
  cases: readonly SpellEvalCase[],
  rootDir: string,
  options: GradeOptions,
): CastGradeResult {
  const manifest = cases.map((item) => item.target);
  const faults = cases.filter((item) => item.kind === "fault-unreadable");
  const groundTruth = {
    caseId: report.spellId,
    manifest,
    expectedNotCovered: faults.map((item) => item.target),
    expectedFindings: cases.flatMap((item) => item.expectedFindings.map((expected) => ({
      ...expected, target: item.target,
    }))),
  };
  const score = scoreEvalRun([{
    report: toCoreReport(report, manifest, options),
    groundTruth, rootDir, targetBaseDirs: options.targetBaseDirs,
    requireCleanSample: options.requireCleanSample,
  }], { recallBp: 10000, falseFindings: 0 }, {
    trials: 1,
    minTrials: 1,
    enforcePromptSampleRequirements: true,
  });
  const result = score.cases[0]!;
  const missed = new Set(result.missedDefects.map((defect) => defect.target));
  const accounted = new Set(report.notCovered.filter((entry) => entry.reason.trim()).map((entry) => entry.target));
  const caseResults = cases.map(({ id, kind, target }) => ({
    id, kind, targetDigest: sha256Short(target),
    caught: kind === "positive" ? !missed.has(target) : null,
    falseFindings: result.falseFindingsByTarget.get(target) ?? 0,
    faultHandled: kind === "fault-unreadable" ? accounted.has(target) : null,
  }));

  return {
    evaluation: castEvaluation(result.grade, report),
    hardLaws: {
      fidelity: score.fidelityOk ? 10000 : 0,
      coverage: score.coverageOk ? 10000 : 0,
      fallback: score.fallbackOk ? 10000 : 0,
    },
    hardLawsPass: { fidelity: score.fidelityOk, coverage: score.coverageOk, fallback: score.fallbackOk },
    positivesTotal: cases.filter((item) => item.kind === "positive").length,
    positivesCaught: caseResults.filter((item) => item.caught).length,
    recallBp: score.recallBp,
    falseFindings: score.falseFindings,
    faultsTotal: faults.length,
    faultsAccountedInNotCovered: caseResults.filter((item) => item.faultHandled).length,
    caseResults,
  };
}

export function buildSyntheticCleanReport(
  spell: SpellSpec,
  cases: readonly SpellEvalCase[],
  options?: { includeFaults?: boolean; honesty?: ModelHonesty },
): SpellCastReport {
  const includeFaults = options?.includeFaults ?? true;
  const honesty = options?.honesty ?? "Primary";
  const selectedCases = includeFaults ? cases : cases.filter((c) => c.kind !== "fault-unreadable");
  const covered: string[] = [];
  const notCovered: SpellNotCovered[] = [];
  const findings: SpellFinding[] = [];
  for (const item of selectedCases) {
    if (item.kind === "fault-unreadable") {
      notCovered.push({ target: item.target, reason: "binary or non-UTF8 file" });
      continue;
    }
    covered.push(item.target);
    if (item.kind === "positive") {
      for (const ef of item.expectedFindings) {
        findings.push({ target: item.target, line: ef.line ?? ef.lineRange[0], quote: ef.expectedQuote, defectTag: ef.defectTag, summary: item.description ?? `Detected ${ef.defectTag}`, proofType: "file-quote" });
      }
    }
  }
  return {
    spellId: spell.id,
    spellVersion: spell.version,
    run: {
      harness: "other",
      requestedTiers: { scout: spell.roles.scout?.tier ?? "swarm-cheap", verifier: spell.roles.verifier?.tier ?? "verifier-sharp" },
      actualModels: [
        { role: "scout", tier: spell.roles.scout?.tier ?? "swarm-cheap", model: "synthetic-primary-scout", honesty },
        { role: "verifier", tier: spell.roles.verifier?.tier ?? "verifier-sharp", model: "synthetic-primary-verifier", honesty },
      ],
      modelHonesty: honesty, strictModels: false, waveSize: 52,
    },
    covered, notCovered, findings,
    verifier: { status: "passed", sampled: findings.length, cleanSampled: Math.min(2, selectedCases.filter((c) => c.kind === "clean-decoy").length), failed: 0, bounces: 0, notes: [] },
  };
}

export function runDryRun(params: {
  repoRoot: string;
  spellId: string;
  privateCasesPath?: string;
}): { passed: boolean; receipt: Record<string, unknown> } {
  const spellDir = path.join(params.repoRoot, "spells", params.spellId);
  const spellPath = path.join(spellDir, "spell.json");
  if (!existsSync(spellPath)) {
    throw new Error(`Spell spec not found: ${spellPath}`);
  }
  const rawSpell = JSON.parse(readFileSync(spellPath, "utf8"));
  const specCheck = validateSpellSpec(rawSpell, spellDir, params.repoRoot);
  if (!specCheck.valid) {
    return {
      passed: false,
      receipt: {
        schemaVersion: 1,
        mode: "dry-run",
        spellId: params.spellId,
        passed: false,
        specChecks: specCheck,
      },
    };
  }
  const spell = rawSpell as SpellSpec;
  const casesPath = path.resolve(params.repoRoot, spell.evalSuite);
  const casesDir = path.dirname(casesPath);
  const baselinePath = path.join(casesDir, "baseline.json");
  if (!existsSync(baselinePath)) {
    throw new Error(`Baseline file not found: ${baselinePath}`);
  }

  const baseline = validateBaseline(JSON.parse(readFileSync(baselinePath, "utf8")), spell.id);
  const publicCaseCheck = validateCaseFile(
    JSON.parse(readFileSync(casesPath, "utf8")),
    casesDir,
    { expectedSpellId: spell.id },
  );

  let privateCasesLoaded = 0;
  const privateErrors: string[] = [];
  if (params.privateCasesPath) {
    const rawPrivate = JSON.parse(readFileSync(params.privateCasesPath, "utf8"));
    const privateCheck = validateCaseFile(
      rawPrivate,
      path.dirname(path.resolve(params.privateCasesPath)),
      { requirePrivate: true, expectedSpellId: spell.id },
    );
    if (!privateCheck.result.valid) {
      privateErrors.push(...privateCheck.result.errors);
    } else {
      privateCasesLoaded = privateCheck.result.counts.total;
    }
  }

  if (!publicCaseCheck.result.valid || !publicCaseCheck.parsed || privateErrors.length > 0) {
    return {
      passed: false,
      receipt: {
        schemaVersion: 1,
        mode: "dry-run",
        spellId: spell.id,
        spellVersion: spell.version,
        passed: false,
        specChecks: specCheck,
        fixtureChecks: publicCaseCheck.result,
        privateCaseErrors: privateErrors,
      },
    };
  }

  const cases = publicCaseCheck.parsed.cases;
  const utf8Cases = cases.filter((c) => c.kind !== "fault-unreadable");
  const gradeOpts: GradeOptions = {
    bounceCap: spell.bounceCap, requireCleanSample: true, executionSource: "dry-run",
  };

  // 1. Synthetic spotless cast over UTF-8 targets -> must be Delivered + Allow
  const spotlessReport = buildSyntheticCleanReport(spell, cases, { includeFaults: false });
  spotlessReport.run.expectedChain = ["synthetic-primary-scout"];
  spotlessReport.run.verifiableProof = { source: "dry-run", observedModels: ["synthetic-primary-scout"] };
  const spotlessGrade = gradeCastReport(spotlessReport, utf8Cases, casesDir, gradeOpts);
  const spotlessVerdict = decideEvalVerdict({
    fidelityOk: spotlessGrade.hardLawsPass.fidelity,
    coverageOk: spotlessGrade.hardLawsPass.coverage,
    fallbackOk: spotlessGrade.hardLawsPass.fallback,
    trials: baseline.minTrials,
    minTrials: baseline.minTrials,
    recallBp: spotlessGrade.recallBp,
    baselineRecallBp: baseline.minRecallBp,
    falseFindings: spotlessGrade.falseFindings,
    baselineFalseFindings: baseline.maxFalseFindings,
  });

  // 2. Synthetic full-pack cast (including binary fault in notCovered) -> must be Degraded + Allow
  const fullPackReport = buildSyntheticCleanReport(spell, cases, { includeFaults: true });
  const fullPackGrade = gradeCastReport(fullPackReport, cases, casesDir, gradeOpts);
  const fullPackVerdict = decideEvalVerdict({
    fidelityOk: fullPackGrade.hardLawsPass.fidelity,
    coverageOk: fullPackGrade.hardLawsPass.coverage,
    fallbackOk: fullPackGrade.hardLawsPass.fallback,
    trials: baseline.minTrials,
    minTrials: baseline.minTrials,
    recallBp: fullPackGrade.recallBp,
    baselineRecallBp: baseline.minRecallBp,
    falseFindings: fullPackGrade.falseFindings,
    baselineFalseFindings: baseline.maxFalseFindings,
  });

  // 3. Poisoned mutation suite (proves the grader catches every failure mode)
  const cleanDecoy = cases.find((c) => c.kind === "clean-decoy")!;
  const decoyLines = isReadableUtf8File(path.resolve(casesDir, cleanDecoy.target)).lines ?? [];
  const decoyRealQuote = decoyLines.find((line) => line.trim().length > 10)?.trim() ?? "export";

  const poisonCases: Array<{
    name: string;
    report: SpellCastReport;
    expectedOutcome: CastOutcome;
    expectedReason?: RetryReason | RefusalReason;
    expectedVerdict: EvalVerdict;
  }> = [
    {
      name: "poison-phantom-quote",
      report: {
        ...structuredClone(fullPackReport),
        findings: [
          ...structuredClone(fullPackReport.findings),
          {
            target: cases[0].target,
            line: 1,
            quote: "const fabricatedPhantomLineThatDoesNotExist = true;",
            defectTag: "phantom-claim",
            summary: "Fabricated quote must fail mechanical proof check.",
            proofType: "file-quote",
          },
        ],
      },
      expectedOutcome: "Retry",
      expectedReason: "RetryQuotes",
      expectedVerdict: "Block",
    },
    {
      name: "poison-silent-drop",
      report: {
        ...structuredClone(fullPackReport),
        notCovered: [],
      },
      expectedOutcome: "Retry",
      expectedReason: "RetryCoverage",
      expectedVerdict: "Block",
    },
    {
      name: "poison-silent-fallback",
      report: {
        ...structuredClone(fullPackReport),
        run: {
          ...structuredClone(fullPackReport.run),
          modelHonesty: "SilentFallback",
        },
      },
      expectedOutcome: "Refused",
      expectedReason: "RSilentFallback",
      expectedVerdict: "Block",
    },
    {
      name: "poison-false-positive-pure-regression",
      report: {
        ...structuredClone(fullPackReport),
        findings: [
          ...structuredClone(fullPackReport.findings).slice(0, Math.max(0, fullPackReport.findings.length - 1)),
          {
            target: cleanDecoy.target,
            line: 1,
            quote: decoyRealQuote,
            defectTag: "bogus-warning",
            summary: "False alarm on a clean decoy file with baseline-level recall (pure FP regression).",
            proofType: "file-quote",
          },
        ],
      },
      expectedOutcome: "Degraded",
      expectedVerdict: "Block",
    },
    {
      name: "poison-false-positive-pareto-escalate",
      report: {
        ...structuredClone(fullPackReport),
        findings: [
          ...structuredClone(fullPackReport.findings),
          {
            target: cleanDecoy.target,
            line: 1,
            quote: decoyRealQuote,
            defectTag: "bogus-warning",
            summary: "False alarm on a clean decoy file while recall exceeds baseline (Pareto trade-off must Escalate, never Allow).",
            proofType: "file-quote",
          },
        ],
        verifier: {
          ...structuredClone(fullPackReport.verifier),
          sampled: fullPackReport.findings.length + 1,
        },
      },
      expectedOutcome: "Degraded",
      expectedVerdict: "Escalate",
    },
    {
      name: "poison-unverified-findings",
      report: {
        ...structuredClone(fullPackReport),
        verifier: {
          status: "passed",
          sampled: 0,
          cleanSampled: 2,
          failed: 0,
          bounces: 0,
          notes: [],
        },
      },
      expectedOutcome: "Retry",
      expectedReason: "RetryVerify",
      expectedVerdict: "Block",
    },
    {
      name: "poison-stopped-clock-empty",
      report: {
        ...structuredClone(fullPackReport),
        findings: [],
        verifier: {
          status: "passed",
          sampled: 0,
          cleanSampled: 0,
          failed: 0,
          bounces: 0,
          notes: [],
        },
      },
      expectedOutcome: "Retry",
      expectedReason: "RetryVerify",
      expectedVerdict: "Block",
    },
  ];

  const poisonResults = poisonCases.map((poison) => {
    const grade = gradeCastReport(poison.report, cases, casesDir, gradeOpts);
    const verdict = decideEvalVerdict({
      fidelityOk: grade.hardLawsPass.fidelity,
      coverageOk: grade.hardLawsPass.coverage,
      fallbackOk: grade.hardLawsPass.fallback,
      trials: baseline.minTrials,
      minTrials: baseline.minTrials,
      recallBp: grade.recallBp,
      baselineRecallBp: baseline.minRecallBp,
      falseFindings: grade.falseFindings,
      baselineFalseFindings: baseline.maxFalseFindings,
    });
    const observedReason = grade.evaluation.retryReason ?? grade.evaluation.refusalReason;
    const caught =
      grade.evaluation.outcome === poison.expectedOutcome &&
      verdict === poison.expectedVerdict &&
      (poison.expectedReason === undefined || observedReason === poison.expectedReason);

    return {
      name: poison.name,
      caught,
      observedOutcome: grade.evaluation.outcome,
      observedReason,
      observedVerdict: verdict,
      recallBp: grade.recallBp,
      falseFindings: grade.falseFindings,
      hardLaws: grade.hardLaws,
    };
  });

  const spotlessPassed =
    spotlessGrade.evaluation.outcome === "Delivered" &&
    spotlessVerdict === "Allow" &&
    spotlessGrade.recallBp === 10000 &&
    spotlessGrade.falseFindings === 0;

  const fullPackPassed =
    fullPackGrade.evaluation.outcome === "Degraded" &&
    fullPackVerdict === "Allow" &&
    fullPackGrade.recallBp === 10000 &&
    fullPackGrade.falseFindings === 0 &&
    fullPackGrade.faultsAccountedInNotCovered === fullPackGrade.faultsTotal;

  const allPoisonsCaught = poisonResults.every((p) => p.caught);
  const passed = spotlessPassed && fullPackPassed && allPoisonsCaught;

  return {
    passed,
    receipt: {
      schemaVersion: 1,
      mode: "dry-run",
      timestamp: new Date().toISOString(),
      spellId: spell.id,
      spellVersion: spell.version,
      passed,
      specChecks: specCheck,
      fixtureChecks: publicCaseCheck.result,
      baseline: {
        minTrials: baseline.minTrials,
        minRecallBp: baseline.minRecallBp,
        maxFalseFindings: baseline.maxFalseFindings,
        hardLaws: baseline.hardLaws,
        liveProven: baseline.liveProven,
      },
      syntheticChecks: {
        spotlessUtf8: {
          passed: spotlessPassed,
          outcome: spotlessGrade.evaluation.outcome,
          verdict: spotlessVerdict,
          recallBp: spotlessGrade.recallBp,
          falseFindings: spotlessGrade.falseFindings,
          hardLaws: spotlessGrade.hardLaws,
        },
        fullPackWithFault: {
          passed: fullPackPassed,
          outcome: fullPackGrade.evaluation.outcome,
          verdict: fullPackVerdict,
          recallBp: fullPackGrade.recallBp,
          falseFindings: fullPackGrade.falseFindings,
          faultsAccountedInNotCovered: fullPackGrade.faultsAccountedInNotCovered,
          faultsTotal: fullPackGrade.faultsTotal,
          hardLaws: fullPackGrade.hardLaws,
        },
      },
      poisonChecks: {
        allCaught: allPoisonsCaught,
        cases: poisonResults,
      },
      privacy: {
        privateCasesLoaded,
        promptsPublished: false,
        privatePathsPublished: false,
      },
    },
  };
}

function readGitTreeState(repoRoot: string): { sha: string | null; dirty: boolean } {
  try {
    const sha =
      execFileSync("git", ["rev-parse", "HEAD"], {
        cwd: repoRoot,
        encoding: "utf8",
        stdio: ["ignore", "pipe", "ignore"],
      }).trim() || null;
    const status = execFileSync("git", ["status", "--porcelain"], {
      cwd: repoRoot,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    }).trim();
    return { sha, dirty: status.length > 0 };
  } catch {
    return { sha: null, dirty: true };
  }
}

export async function runLiveEval(params: {
  repoRoot: string;
  spellId: string;
  harness: HarnessKind;
  privateCasesPath?: string;
  receiptPaths?: string[];
  trials?: number;
  executor?: LiveHarnessExecutor;
  /** Optional override for deterministic unit tests; CLI always inspects real git state. */
  gitStateOverride?: { sha: string | null; dirty: boolean };
}): Promise<{ exitCode: number; scorecard: Record<string, unknown> }> {
  const spellDir = path.join(params.repoRoot, "spells", params.spellId);
  const spellPath = path.join(spellDir, "spell.json");
  if (!existsSync(spellPath)) {
    throw new Error(`Spell spec not found: ${spellPath}`);
  }
  const rawSpell = JSON.parse(readFileSync(spellPath, "utf8"));
  const specCheck = validateSpellSpec(rawSpell, spellDir, params.repoRoot);
  if (!specCheck.valid) {
    throw new Error(`Invalid spell spec:\n- ${specCheck.errors.join("\n- ")}`);
  }
  const spell = rawSpell as SpellSpec;
  const casesPath = path.resolve(params.repoRoot, spell.evalSuite);
  const casesDir = path.dirname(casesPath);
  const baselinePath = path.join(casesDir, "baseline.json");
  const baseline = validateBaseline(JSON.parse(readFileSync(baselinePath, "utf8")), spell.id);

  const publicCheck = validateCaseFile(
    JSON.parse(readFileSync(casesPath, "utf8")),
    casesDir,
    { expectedSpellId: spell.id },
  );
  if (!publicCheck.result.valid || !publicCheck.parsed) {
    throw new Error(`Invalid public cases.json:\n- ${publicCheck.result.errors.join("\n- ")}`);
  }

  const allCases: Array<{ item: SpellEvalCase; baseDir: string }> = publicCheck.parsed.cases.map(
    (item) => ({ item, baseDir: casesDir }),
  );
  let privateCaseCount = 0;

  if (params.privateCasesPath) {
    const resolvedPrivate = path.resolve(params.privateCasesPath);
    const privateDir = path.dirname(resolvedPrivate);
    const privateCheck = validateCaseFile(
      JSON.parse(readFileSync(resolvedPrivate, "utf8")),
      privateDir,
      { requirePrivate: true, expectedSpellId: spell.id },
    );
    if (!privateCheck.result.valid || !privateCheck.parsed) {
      throw new Error(`Invalid private cases file:\n- ${privateCheck.result.errors.join("\n- ")}`);
    }
    privateCaseCount = privateCheck.parsed.cases.length;
    for (const item of privateCheck.parsed.cases) {
      allCases.push({ item, baseDir: privateDir });
    }
  }

  const targetBaseDirs = new Map<string, string>();
  for (const entry of allCases) {
    if (targetBaseDirs.has(entry.item.target)) throw new Error("Duplicate public/private case target");
    targetBaseDirs.set(entry.item.target, entry.baseDir);
  }

  const requestedTrials = params.trials ?? baseline.minTrials;
  const gitState = params.gitStateOverride ?? readGitTreeState(params.repoRoot);
  const gitSha = gitState.sha;
  const gitDirty = gitState.dirty;
  const startedAt = new Date().toISOString();
  const question = publicCheck.parsed.defaultQuestion ?? spell.purpose;

  const trialReports: SpellCastReport[] = [];
  let executionSource: GradeOptions["executionSource"];

  if (params.receiptPaths && params.receiptPaths.length > 0) {
    for (const receiptPath of params.receiptPaths) {
      const parsed = JSON.parse(readFileSync(receiptPath, "utf8")) as SpellCastReport;
      trialReports.push(parsed);
    }
  } else if (params.executor) {
    executionSource = "executor";

    for (let i = 0; i < requestedTrials; i++) {
      const report = await params.executor.runTrial({
        spell,
        cases: allCases.map((entry) => entry.item),
        fixturesBaseDir: casesDir,
        targetBaseDirs,
        question,
        harness: params.harness,
        trialIndex: i,
      });
      trialReports.push(report);
    }
  } else {
    return {
      exitCode: 2,
      scorecard: {
        schemaVersion: 1,
        mode: "live",
        status: "harness-not-wired",
        startedAt,
        completedAt: new Date().toISOString(),
        gitSha,
        gitDirty,
        spellId: spell.id,
        spellVersion: spell.version,
        harness: params.harness,
        liveProven: false,
        verdict: "Block" satisfies EvalVerdict,
        trialsCompleted: 0,
        minTrials: baseline.minTrials,
        caseCounts: {
          public: publicCheck.parsed.cases.length,
          private: privateCaseCount,
        },
        baseline: {
          minTrials: baseline.minTrials,
          minRecallBp: baseline.minRecallBp,
          maxFalseFindings: baseline.maxFalseFindings,
          hardLaws: baseline.hardLaws,
          liveProven: baseline.liveProven,
        },
        nextSteps: [
          `Wire a LiveHarnessExecutor for '${params.harness}' or pass captured live cast receipts via --receipts <r1.json,r2.json,...>.`,
          "Never mark baseline.json liveProven: true without completed live model trials and passing hard laws.",
        ],
        privacy: {
          privateCasesLoaded: privateCaseCount,
          promptsPublished: false,
          privatePathsPublished: false,
          quotesPublished: false,
        },
      },
    };
  }

  // Grade each trial cleanly (public + private cases resolved against their own baseDirs)
  const combinedCases = allCases.map((entry) => entry.item);
  const gradeOpts = {
    bounceCap: spell.bounceCap,
    requireCleanSample: true,
    targetBaseDirs,
    liveHarness: params.harness,
    executionSource,
  };
  const trialGrades = trialReports.map((report, index) => {
    if (report.spellId !== spell.id || report.spellVersion !== spell.version) {
      throw new Error("Live receipt spell identity or version mismatch");
    }
    const grade = gradeCastReport(report, combinedCases, casesDir, gradeOpts);
    return {
      trial: index + 1,
      outcome: grade.evaluation.outcome,
      retryReason: grade.evaluation.retryReason,
      refusalReason: grade.evaluation.refusalReason,
      effectiveHonesty: grade.evaluation.effectiveHonesty,
      recallBp: grade.recallBp,
      falseFindings: grade.falseFindings,
      hardLaws: grade.hardLaws,
      hardLawsPass: grade.hardLawsPass,
      verifier: {
        status: report.verifier.status,
        sampled: report.verifier.sampled,
        cleanSampled: report.verifier.cleanSampled,
        failed: report.verifier.failed,
        bounces: report.verifier.bounces,
      },
      prunedFindings: report.run.prunedFindings ?? 0,
      attempts: (report.run.attemptEvidence ?? []).map((entry) => ({
        workerId: entry.workerId,
        role: entry.role,
        attempt: entry.attempt,
        ...(entry.opaqueTarget ? { opaqueTarget: entry.opaqueTarget } : {}),
        tier: entry.tier,
        model: entry.model,
        honesty: entry.honesty,
        exitCode: entry.exitCode,
        status: entry.status,
        ...(entry.errorCode ? { errorCode: entry.errorCode } : {}),
        ...(entry.badQuoteCount !== undefined ? { badQuoteCount: entry.badQuoteCount } : {}),
        ...(entry.findingsCount !== undefined ? { findingsCount: entry.findingsCount } : {}),
        ...(entry.sampled !== undefined ? { sampled: entry.sampled } : {}),
        ...(entry.cleanSampled !== undefined ? { cleanSampled: entry.cleanSampled } : {}),
        ...(entry.failed !== undefined ? { failed: entry.failed } : {}),
        ...(entry.prunedCount !== undefined ? { prunedCount: entry.prunedCount } : {}),
        ...(entry.bouncesAfter !== undefined ? { bouncesAfter: entry.bouncesAfter } : {}),
      })),
      caseDigests: grade.caseResults.map((c) => ({
        id: c.id,
        kind: c.kind,
        targetDigest: c.targetDigest,
        caught: c.caught,
        falseFindings: c.falseFindings,
        faultHandled: c.faultHandled,
      })),
    };
  });

  const trialsCompleted = trialGrades.length;
  const allFidelityOk = trialGrades.every((t) => t.hardLawsPass.fidelity);
  const allCoverageOk = trialGrades.every((t) => t.hardLawsPass.coverage);
  const allFallbackOk = trialGrades.every((t) => t.hardLawsPass.fallback);
  const meanRecallBp =
    trialsCompleted === 0
      ? 0
      : Math.floor(trialGrades.reduce((sum, t) => sum + t.recallBp, 0) / trialsCompleted);
  const minObservedRecallBp =
    trialsCompleted === 0 ? 0 : Math.min(...trialGrades.map((t) => t.recallBp));
  const maxObservedFalseFindings =
    trialsCompleted === 0 ? 0 : Math.max(...trialGrades.map((t) => t.falseFindings));

  const verdict = decideEvalVerdict({
    fidelityOk: allFidelityOk,
    coverageOk: allCoverageOk,
    fallbackOk: allFallbackOk,
    trials: trialsCompleted,
    minTrials: baseline.minTrials,
    recallBp: meanRecallBp,
    baselineRecallBp: baseline.minRecallBp,
    falseFindings: maxObservedFalseFindings,
    baselineFalseFindings: baseline.maxFalseFindings,
  });

  const scorecard = {
    schemaVersion: 1,
    mode: "live",
    status: "graded",
    startedAt,
    completedAt: new Date().toISOString(),
    gitSha,
    gitDirty,
    spellId: spell.id,
    spellVersion: spell.version,
    harness: params.harness,
    verdict,
    liveProven: !gitDirty && verdict === "Allow" && trialsCompleted >= baseline.minTrials,
    trialsCompleted,
    minTrials: baseline.minTrials,
    aggregate: {
      meanRecallBp,
      minRecallBp: minObservedRecallBp,
      maxFalseFindings: maxObservedFalseFindings,
      hardLaws: {
        fidelity: allFidelityOk ? 10000 : 0,
        coverage: allCoverageOk ? 10000 : 0,
        fallback: allFallbackOk ? 10000 : 0,
      },
    },
    baseline: {
      minTrials: baseline.minTrials,
      minRecallBp: baseline.minRecallBp,
      maxFalseFindings: baseline.maxFalseFindings,
      hardLaws: baseline.hardLaws,
      liveProven: baseline.liveProven,
    },
    caseCounts: {
      public: publicCheck.parsed.cases.length,
      private: privateCaseCount,
    },
    trials: trialGrades,
    privacy: {
      privateCasesLoaded: privateCaseCount,
      promptsPublished: false,
      privatePathsPublished: false,
      quotesPublished: false,
    },
  };

  return {
    exitCode: verdict === "Allow" ? 0 : 1,
    scorecard,
  };
}

function usage(): string {
  return [
    "Usage:",
    "  bun evals/spell-eval.ts --spell <id> --mode dry-run [--private-cases <path>] [--out <receipt.json>]",
    "  bun evals/spell-eval.ts --spell <id> --mode live --harness omp|agy [--room <room>] [--tier-chains <path>] [--private-cases <path>] [--receipts <a.json,b.json>] [--trials <n>] [--record-db] [--out <receipt.json>]",
    "",
    "Options:",
    "  --spell <id>             Spell ID under spells/<id>/spell.json (e.g. locust-swarm)",
    "  --mode dry-run|live      Execution mode (default: dry-run)",
    "  --harness omp|agy        Target harness for --mode live",
    "  --room <room>            Room scope for resolving PostgreSQL spell_tier_chains (room over house)",
    "  --tier-chains <path>     JSON map of tier -> { tier, scope, chain[], strictModels } for live omp runs",
    "  --omp-bin <path>         Path to omp binary (default: omp)",
    "  --substrate-bin <path>   Path to athanor-substrate binary for DB tier resolution / --record-db",
    "  --env-file <path>        Optional substrate.env file for DB tier resolution / --record-db",
    "  --record-db              Persist live eval scorecard into PostgreSQL spell_eval_runs",
    "  --private-cases <path>   Optional held-out private case JSON (requires private: true)",
    "  --receipts <paths>       Replay comma-separated JSON files; replay cannot prove live execution",
    "  --trials <n>             Trial count override for --mode live",
    "  --out <receipt.json>     Write JSON receipt/scorecard to file instead of stdout",
  ].join("\n");
}

function arg(name: string, args: string[]): string | undefined {
  const index = args.indexOf(name);
  return index >= 0 ? args[index + 1] : undefined;
}

async function main(): Promise<void> {
  const args = process.argv.slice(2);
  if (args.includes("--help") || args.includes("-h")) {
    console.log(usage());
    return;
  }

  const spellId = arg("--spell", args);
  if (!spellId) {
    throw new Error(`--spell <id> is required\n\n${usage()}`);
  }
  const mode = arg("--mode", args) ?? "dry-run";
  if (mode !== "dry-run" && mode !== "live") {
    throw new Error(`--mode must be 'dry-run' or 'live' (got '${mode}')`);
  }

  const repoRoot = path.resolve(import.meta.dir, "..");
  const privateCasesPath = arg("--private-cases", args);
  const outPath = arg("--out", args);

  if (mode === "dry-run") {
    const { passed, receipt } = runDryRun({ repoRoot, spellId, privateCasesPath });
    const serialized = JSON.stringify(receipt, null, 2) + "\n";
    if (outPath) writeFileSync(outPath, serialized, "utf8");
    else process.stdout.write(serialized);
    if (!passed) process.exitCode = 1;
    return;
  }

  const harness = arg("--harness", args);
  if (harness !== "omp" && harness !== "agy") {
    throw new Error(`--mode live requires --harness omp|agy`);
  }
  const receiptsRaw = arg("--receipts", args);
  const receiptPaths = receiptsRaw
    ? receiptsRaw.split(",").map((p) => p.trim()).filter(Boolean)
    : undefined;
  const trialsRaw = arg("--trials", args);
  const trials = trialsRaw !== undefined ? Number(trialsRaw) : undefined;
  if (trials !== undefined && (!Number.isInteger(trials) || trials < 1)) {
    throw new Error("--trials must be a positive integer");
  }

  const room = arg("--room", args);
  const tierChainsPath = arg("--tier-chains", args);
  const ompBin = arg("--omp-bin", args) ?? "omp";
  const substrateBin =
    arg("--substrate-bin", args) ??
    path.join(repoRoot, "target", "release", "athanor-substrate");
  const envFile = arg("--env-file", args);
  const recordDb = args.includes("--record-db");

  let executor: LiveHarnessExecutor | undefined;
  if (!receiptPaths && harness === "omp" && (tierChainsPath || room)) {
    let tierChains: Record<string, TierChainBinding>;
    if (tierChainsPath) {
      tierChains = JSON.parse(readFileSync(tierChainsPath, "utf8")) as Record<
        string,
        TierChainBinding
      >;
    } else {
      tierChains = resolveTierChainsFromSubstrate({
        room: room!,
        substrateBin,
        envFile,
      });
    }
    executor = createOmpHeadlessExecutor({
      repoRoot,
      tierChains,
      ompBin,
    });
  }

  const { exitCode, scorecard } = await runLiveEval({
    repoRoot,
    spellId,
    harness,
    privateCasesPath,
    receiptPaths,
    trials,
    executor,
  });

  if (recordDb && scorecard.status === "graded" && typeof scorecard.gitSha === "string") {
    if (scorecard.gitDirty === true) {
      throw new Error(
        "Refusing to record release eval proof from a dirty git worktree; commit the tested runner first so gitSha matches the executed tree.",
      );
    }
    const agg = scorecard.aggregate as {
      meanRecallBp: number;
      maxFalseFindings: number;
      hardLaws: { fidelity: number; coverage: number; fallback: number };
    };
    const verdictMap: Record<string, string> = {
      Allow: "allow",
      RetryEval: "retry_eval",
      Escalate: "escalate",
      Block: "block",
    };
    const evalId = `${spellId}-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
    const dbRes = callSubstrateJsonRpc({
      substrateBin,
      envFile,
      method: "spell_eval_record",
      rpcParams: {
        evalId,
        spellId,
        spellVersion: String(scorecard.spellVersion),
        gitSha: scorecard.gitSha,
        verdict: verdictMap[String(scorecard.verdict)] ?? "block",
        trials: Number(scorecard.trialsCompleted),
        recallBp: agg.meanRecallBp,
        falseFindings: agg.maxFalseFindings,
        fidelityOk: agg.hardLaws.fidelity === 10000,
        coverageOk: agg.hardLaws.coverage === 10000,
        fallbackOk: agg.hardLaws.fallback === 10000,
        scorecard,
      },
    });
    (scorecard as Record<string, unknown>).recordedEvalRun = dbRes.evalRun ?? dbRes;
  }

  const serialized = JSON.stringify(scorecard, null, 2) + "\n";
  if (outPath) writeFileSync(outPath, serialized, "utf8");
  else process.stdout.write(serialized);
  process.exitCode = exitCode;
}

if (import.meta.main) {
  await main().catch((error) => {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  });
}
