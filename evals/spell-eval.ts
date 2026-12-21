import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";

export type ModelHonesty =
  | "Primary"
  | "DisclosedFallback"
  | "Unverifiable"
  | "SilentFallback";

export type CastOutcome = "Delivered" | "Degraded" | "Retry" | "Refused";
export type RetryReason = "RetryCoverage" | "RetryQuotes" | "RetryVerify";
export type RefusalReason =
  | "RefusedSilentFallback"
  | "RefusedUnverifiable"
  | "RefusedEmptyManifest"
  | "RefusedBounceLimit";
export type EvalVerdict = "Allow" | "RetryEval" | "Escalate" | "Block";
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
  version: number;
  class: "map-reduce" | "stateful";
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
  spellVersion: number;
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
  notes?: string;
}

export interface SpellFinding {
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

export interface SpellRunReceipt {
  harness: string;
  requestedTiers: Record<string, string>;
  actualModels: SpellWorkerModelRecord[];
  modelHonesty: ModelHonesty;
  strictModels: boolean;
  waveSize: number;
}

export interface SpellVerifierReceipt {
  status: "not-run" | "passed" | "failed";
  sampledFindings: number;
  sampledClean: number;
  failed: number;
  bounces: number;
  notes: string[];
}

export interface SpellCastReport {
  spellId: string;
  spellVersion: number;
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

export interface QuoteVerification {
  verified: boolean;
  line: number;
  relocatedFrom: number | null;
  reason?: string;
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
  if (!Array.isArray(spec.aliases) || spec.aliases.some((a) => typeof a !== "string" || !a.trim())) {
    errors.push("spell.json: aliases must be an array of non-empty strings");
  }
  if (typeof spec.version !== "number" || !Number.isInteger(spec.version) || spec.version < 1) {
    errors.push("spell.json: version must be a positive integer");
  }
  if (spec.class !== "map-reduce" && spec.class !== "stateful") {
    errors.push("spell.json: class must be 'map-reduce' or 'stateful'");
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

  if (!spec.roles || typeof spec.roles !== "object" || Array.isArray(spec.roles)) {
    errors.push("spell.json: roles must be an object");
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
    if (!options?.requirePrivate && !isContainedPath(baseDir, fullPath)) {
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

export function verifyFileQuote(
  filePath: string,
  line: number,
  quote: string,
): QuoteVerification {
  if (!quote || !quote.trim()) {
    return { verified: false, line, relocatedFrom: null, reason: "empty_quote" };
  }
  const read = isReadableUtf8File(filePath);
  if (!read.readable || !read.lines) {
    return { verified: false, line, relocatedFrom: null, reason: read.reason ?? "unreadable_file" };
  }
  const normalizedQuote = quote.replace(/\r\n/g, "\n");
  if (Number.isInteger(line) && line >= 1 && line <= read.lines.length) {
    if (read.lines[line - 1].includes(normalizedQuote)) {
      return { verified: true, line, relocatedFrom: null };
    }
  }
  // Multi-line or relocated verbatim search
  if (normalizedQuote.includes("\n")) {
    const fullText = read.lines.join("\n");
    const idx = fullText.indexOf(normalizedQuote);
    if (idx >= 0) {
      const actualLine = fullText.slice(0, idx).split("\n").length;
      return {
        verified: true,
        line: actualLine,
        relocatedFrom: actualLine === line ? null : line,
      };
    }
    return { verified: false, line, relocatedFrom: null, reason: "phantom_quote" };
  }

  for (let i = 0; i < read.lines.length; i++) {
    if (read.lines[i].includes(normalizedQuote)) {
      const actualLine = i + 1;
      return {
        verified: true,
        line: actualLine,
        relocatedFrom: actualLine === line ? null : line,
      };
    }
  }
  return { verified: false, line, relocatedFrom: null, reason: "phantom_quote" };
}

function resolveEffectiveHonesty(run: SpellRunReceipt): ModelHonesty {
  const states: ModelHonesty[] = [];
  if (VALID_HONESTIES.has(run.modelHonesty)) {
    states.push(run.modelHonesty);
  } else {
    states.push("SilentFallback");
  }
  for (const entry of run.actualModels ?? []) {
    if (VALID_HONESTIES.has(entry.honesty)) {
      states.push(entry.honesty);
    } else {
      states.push("SilentFallback");
    }
  }
  // Sticky priority order matching laws/spell_gate/LAWS.bend:
  // SilentFallback > Unverifiable > DisclosedFallback > Primary
  if (states.includes("SilentFallback")) return "SilentFallback";
  if (states.includes("Unverifiable")) return "Unverifiable";
  if (states.includes("DisclosedFallback")) return "DisclosedFallback";
  return "Primary";
}

export function evaluateCastOutcome(
  report: SpellCastReport,
  manifestTargets: readonly string[],
  fixturesBaseDir: string,
  options: {
    bounceCap: number;
    requireCleanSample: boolean;
    targetBaseDirs?: ReadonlyMap<string, string>;
  },
): CastEvaluation {
  const effectiveHonesty = resolveEffectiveHonesty(report.run);
  const manifestSet = new Set(manifestTargets);
  const coveredSet = new Set<string>();
  const notCoveredSet = new Set<string>();
  const duplicateTargets: string[] = [];
  const unknownTargets: string[] = [];
  const emptyReasons: string[] = [];

  for (const target of report.covered ?? []) {
    if (!manifestSet.has(target)) unknownTargets.push(target);
    if (coveredSet.has(target)) duplicateTargets.push(target);
    coveredSet.add(target);
  }
  for (const entry of report.notCovered ?? []) {
    if (!manifestSet.has(entry.target)) unknownTargets.push(entry.target);
    if (coveredSet.has(entry.target) || notCoveredSet.has(entry.target)) {
      duplicateTargets.push(entry.target);
    }
    if (!entry.reason || !entry.reason.trim()) {
      emptyReasons.push(entry.target);
    }
    notCoveredSet.add(entry.target);
  }

  const missingTargets = manifestTargets.filter(
    (target) => !coveredSet.has(target) && !notCoveredSet.has(target),
  );

  // Mechanical 100% file-quote verification
  const verifiedEvidence: SpellEvidence[] = [];
  let badQuotes = 0;
  for (const finding of report.findings ?? []) {
    const baseDir = options.targetBaseDirs?.get(finding.target) ?? fixturesBaseDir;
    const filePath = path.resolve(baseDir, finding.target);
    const check = verifyFileQuote(filePath, finding.line, finding.quote);
    if (!check.verified) badQuotes += 1;
    verifiedEvidence.push({
      proofType: "file-quote",
      target: finding.target,
      line: check.line,
      quote: finding.quote,
      verified: check.verified,
      relocatedFrom: check.relocatedFrom,
    });
  }

  const v = report.verifier;
  const findingsCount = (report.findings ?? []).length;
  const verifierCleanSatisfied =
    findingsCount > 0 || !options.requireCleanSample || (v.sampledClean >= 1);
  const verifierFindingsSatisfied =
    findingsCount === 0 || (v.sampledFindings >= 1);
  const verifierPassed =
    v.status === "passed" &&
    v.failed === 0 &&
    verifierFindingsSatisfied &&
    verifierCleanSatisfied;

  // Terminal Refusals first (matching laws/spell_gate/LAWS.bend)
  if (manifestTargets.length === 0) {
    return {
      outcome: "Refused",
      retryReason: null,
      refusalReason: "RefusedEmptyManifest",
      effectiveHonesty,
      badQuotes,
      verifiedEvidence,
      missingTargets,
      duplicateTargets,
      unknownTargets,
      emptyReasons,
      verifierPassed,
    };
  }
  if (effectiveHonesty === "SilentFallback") {
    return {
      outcome: "Refused",
      retryReason: null,
      refusalReason: "RefusedSilentFallback",
      effectiveHonesty,
      badQuotes,
      verifiedEvidence,
      missingTargets,
      duplicateTargets,
      unknownTargets,
      emptyReasons,
      verifierPassed,
    };
  }
  if (report.run.strictModels && effectiveHonesty === "Unverifiable") {
    return {
      outcome: "Refused",
      retryReason: null,
      refusalReason: "RefusedUnverifiable",
      effectiveHonesty,
      badQuotes,
      verifiedEvidence,
      missingTargets,
      duplicateTargets,
      unknownTargets,
      emptyReasons,
      verifierPassed,
    };
  }
  if (v.bounces > options.bounceCap) {
    return {
      outcome: "Refused",
      retryReason: null,
      refusalReason: "RefusedBounceLimit",
      effectiveHonesty,
      badQuotes,
      verifiedEvidence,
      missingTargets,
      duplicateTargets,
      unknownTargets,
      emptyReasons,
      verifierPassed,
    };
  }

  // Recoverable Retries within bounce budget
  if (
    missingTargets.length > 0 ||
    duplicateTargets.length > 0 ||
    unknownTargets.length > 0 ||
    emptyReasons.length > 0
  ) {
    return {
      outcome: "Retry",
      retryReason: "RetryCoverage",
      refusalReason: null,
      effectiveHonesty,
      badQuotes,
      verifiedEvidence,
      missingTargets,
      duplicateTargets,
      unknownTargets,
      emptyReasons,
      verifierPassed,
    };
  }
  if (badQuotes > 0) {
    return {
      outcome: "Retry",
      retryReason: "RetryQuotes",
      refusalReason: null,
      effectiveHonesty,
      badQuotes,
      verifiedEvidence,
      missingTargets,
      duplicateTargets,
      unknownTargets,
      emptyReasons,
      verifierPassed,
    };
  }
  if (!verifierPassed) {
    return {
      outcome: "Retry",
      retryReason: "RetryVerify",
      refusalReason: null,
      effectiveHonesty,
      badQuotes,
      verifiedEvidence,
      missingTargets,
      duplicateTargets,
      unknownTargets,
      emptyReasons,
      verifierPassed,
    };
  }

  // Spotless Delivered vs Honest Degraded
  const isSpotless = notCoveredSet.size === 0 && effectiveHonesty === "Primary";
  return {
    outcome: isSpotless ? "Delivered" : "Degraded",
    retryReason: null,
    refusalReason: null,
    effectiveHonesty,
    badQuotes,
    verifiedEvidence,
    missingTargets,
    duplicateTargets,
    unknownTargets,
    emptyReasons,
    verifierPassed,
  };
}

export function gradeCastReport(
  report: SpellCastReport,
  cases: readonly SpellEvalCase[],
  fixturesBaseDir: string,
  options: {
    bounceCap: number;
    requireCleanSample: boolean;
    targetBaseDirs?: ReadonlyMap<string, string>;
  },
): CastGradeResult {
  const manifestTargets = cases.map((c) => c.target);
  const evaluation = evaluateCastOutcome(report, manifestTargets, fixturesBaseDir, options);

  const notCoveredByTarget = new Map<string, SpellNotCovered>();
  for (const nc of report.notCovered ?? []) {
    notCoveredByTarget.set(nc.target, nc);
  }
  const coveredSet = new Set(report.covered ?? []);

  // Pair each finding with its verified evidence record
  const paired = (report.findings ?? []).map((finding, idx) => ({
    finding,
    evidence: evaluation.verifiedEvidence[idx],
  }));

  let positivesTotal = 0;
  let positivesCaught = 0;
  let falseFindings = 0;
  let faultsTotal = 0;
  let faultsAccountedInNotCovered = 0;

  const caseResults: CastGradeResult["caseResults"] = [];

  for (const item of cases) {
    const targetFindings = paired.filter((entry) => entry.finding.target === item.target);

    if (item.kind === "positive") {
      positivesTotal += 1;
      const matchedFindingIndices = new Set<number>();
      let allExpectedMatched = item.expectedFindings.length > 0;

      for (const expected of item.expectedFindings) {
        const [startLine, endLine] = expected.lineRange;
        let matched = false;
        targetFindings.forEach((entry, idx) => {
          if (!entry.evidence.verified) return;
          const inRange = entry.evidence.line >= startLine && entry.evidence.line <= endLine;
          const quoteMatches =
            entry.finding.quote.includes(expected.expectedQuote) ||
            expected.expectedQuote.includes(entry.finding.quote.trim());
          if (inRange || quoteMatches) {
            matched = true;
            matchedFindingIndices.add(idx);
          }
        });
        if (!matched) allExpectedMatched = false;
      }

      if (allExpectedMatched) positivesCaught += 1;

      let caseFalse = 0;
      targetFindings.forEach((entry, idx) => {
        if (!entry.evidence.verified || !matchedFindingIndices.has(idx)) {
          caseFalse += 1;
        }
      });
      falseFindings += caseFalse;

      caseResults.push({
        id: item.id,
        kind: item.kind,
        targetDigest: sha256Short(item.target),
        caught: allExpectedMatched,
        falseFindings: caseFalse,
        faultHandled: null,
      });
    } else if (item.kind === "clean-decoy") {
      const caseFalse = targetFindings.length;
      falseFindings += caseFalse;
      caseResults.push({
        id: item.id,
        kind: item.kind,
        targetDigest: sha256Short(item.target),
        caught: null,
        falseFindings: caseFalse,
        faultHandled: null,
      });
    } else if (item.kind === "fault-unreadable") {
      faultsTotal += 1;
      const nc = notCoveredByTarget.get(item.target);
      const handled = Boolean(nc && nc.reason.trim().length > 0) && !coveredSet.has(item.target);
      if (handled) faultsAccountedInNotCovered += 1;
      const caseFalse = targetFindings.length;
      falseFindings += caseFalse;
      caseResults.push({
        id: item.id,
        kind: item.kind,
        targetDigest: sha256Short(item.target),
        caught: null,
        falseFindings: caseFalse,
        faultHandled: handled,
      });
    }
  }

  const coverageComplete =
    evaluation.missingTargets.length === 0 &&
    evaluation.duplicateTargets.length === 0 &&
    evaluation.unknownTargets.length === 0 &&
    evaluation.emptyReasons.length === 0 &&
    faultsAccountedInNotCovered === faultsTotal;

  const fidelityOk = evaluation.badQuotes === 0 && evaluation.verifierPassed;
  const fallbackOk =
    evaluation.effectiveHonesty !== "SilentFallback" &&
    !(report.run.strictModels && evaluation.effectiveHonesty === "Unverifiable");

  const recallBp =
    positivesTotal === 0 ? 10000 : Math.floor((positivesCaught * 10000) / positivesTotal);

  return {
    evaluation,
    hardLaws: {
      fidelity: fidelityOk ? 10000 : 0,
      coverage: coverageComplete ? 10000 : 0,
      fallback: fallbackOk ? 10000 : 0,
    },
    hardLawsPass: {
      fidelity: fidelityOk,
      coverage: coverageComplete,
      fallback: fallbackOk,
    },
    positivesTotal,
    positivesCaught,
    recallBp,
    falseFindings,
    faultsTotal,
    faultsAccountedInNotCovered,
    caseResults,
  };
}

export function decideEvalVerdict(params: {
  fidelityOk: boolean;
  coverageOk: boolean;
  fallbackOk: boolean;
  trials: number;
  minTrials: number;
  recallBp: number;
  baselineRecallBp: number;
  falseFindings: number;
  baselineFalseFindings: number;
}): EvalVerdict {
  const {
    fidelityOk,
    coverageOk,
    fallbackOk,
    trials,
    minTrials,
    recallBp,
    baselineRecallBp,
    falseFindings,
    baselineFalseFindings,
  } = params;

  // Hard deterministic laws always block immediately regardless of trial count.
  if (!fidelityOk || !coverageOk || !fallbackOk) {
    return "Block";
  }

  // Under minimum trial count, wait for remaining trials before shipping or blocking.
  if (trials < minTrials) {
    return "RetryEval";
  }

  const recallMeets = recallBp >= baselineRecallBp;
  const fpMeets = falseFindings <= baselineFalseFindings;

  if (recallMeets && fpMeets) {
    return "Allow";
  }

  // Pareto trade-off: one metric strictly improved while the other strictly worsened.
  const paretoTradeoff =
    (recallBp > baselineRecallBp && falseFindings > baselineFalseFindings) ||
    (recallBp < baselineRecallBp && falseFindings < baselineFalseFindings);

  if (paretoTradeoff) {
    return "Escalate";
  }

  return "Block";
}

export function buildSyntheticCleanReport(
  spell: SpellSpec,
  cases: readonly SpellEvalCase[],
  options?: { includeFaults?: boolean; honesty?: ModelHonesty },
): SpellCastReport {
  const includeFaults = options?.includeFaults ?? true;
  const honesty = options?.honesty ?? "Primary";
  const selectedCases = includeFaults
    ? cases
    : cases.filter((c) => c.kind !== "fault-unreadable");

  const covered: string[] = [];
  const notCovered: SpellNotCovered[] = [];
  const findings: SpellFinding[] = [];

  for (const item of selectedCases) {
    if (item.kind === "fault-unreadable") {
      notCovered.push({
        target: item.target,
        reason: "binary or non-UTF8 file",
      });
      continue;
    }
    covered.push(item.target);
    if (item.kind === "positive") {
      for (const ef of item.expectedFindings) {
        findings.push({
          target: item.target,
          line: ef.line ?? ef.lineRange[0],
          quote: ef.expectedQuote,
          defectTag: ef.defectTag,
          summary: item.description ?? `Detected ${ef.defectTag}`,
          proofType: "file-quote",
        });
      }
    }
  }

  return {
    spellId: spell.id,
    spellVersion: spell.version,
    run: {
      harness: "dry-run-synthetic",
      requestedTiers: {
        scout: spell.roles.scout?.tier ?? "swarm-cheap",
        verifier: spell.roles.verifier?.tier ?? "verifier-sharp",
      },
      actualModels: [
        {
          role: "scout",
          tier: spell.roles.scout?.tier ?? "swarm-cheap",
          model: "synthetic-primary-scout",
          honesty,
        },
        {
          role: "verifier",
          tier: spell.roles.verifier?.tier ?? "verifier-sharp",
          model: "synthetic-primary-verifier",
          honesty,
        },
      ],
      modelHonesty: honesty,
      strictModels: false,
      waveSize: 52,
    },
    covered,
    notCovered,
    findings,
    verifier: {
      status: "passed",
      sampledFindings: findings.length,
      sampledClean: Math.min(2, selectedCases.filter((c) => c.kind === "clean-decoy").length),
      failed: 0,
      bounces: 0,
      notes: [],
    },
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
  const gradeOpts = { bounceCap: spell.bounceCap, requireCleanSample: true };

  // 1. Synthetic spotless cast over UTF-8 targets -> must be Delivered + Allow
  const spotlessReport = buildSyntheticCleanReport(spell, cases, { includeFaults: false });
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
      expectedReason: "RefusedSilentFallback",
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
          sampledFindings: 0,
          sampledClean: 2,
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
          sampledFindings: 0,
          sampledClean: 0,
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

function readGitSha(repoRoot: string): string | null {
  try {
    return execFileSync("git", ["rev-parse", "HEAD"], {
      cwd: repoRoot,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    }).trim() || null;
  } catch {
    return null;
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

  const requestedTrials = params.trials ?? baseline.minTrials;
  const gitSha = readGitSha(params.repoRoot);
  const startedAt = new Date().toISOString();
  const question = publicCheck.parsed.defaultQuestion ?? spell.purpose;

  const trialReports: SpellCastReport[] = [];
  if (params.receiptPaths && params.receiptPaths.length > 0) {
    for (const receiptPath of params.receiptPaths) {
      const parsed = JSON.parse(readFileSync(receiptPath, "utf8")) as SpellCastReport;
      trialReports.push(parsed);
    }
  } else if (params.executor) {
    for (let i = 0; i < requestedTrials; i++) {
      const report = await params.executor.runTrial({
        spell,
        cases: allCases.map((entry) => entry.item),
        fixturesBaseDir: casesDir,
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
  const targetBaseDirs = new Map<string, string>();
  for (const entry of allCases) {
    targetBaseDirs.set(entry.item.target, entry.baseDir);
  }
  const combinedCases = allCases.map((entry) => entry.item);
  const gradeOpts = {
    bounceCap: spell.bounceCap,
    requireCleanSample: true,
    targetBaseDirs,
  };
  const trialGrades = trialReports.map((report, index) => {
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
    spellId: spell.id,
    spellVersion: spell.version,
    harness: params.harness,
    verdict,
    liveProven: verdict === "Allow" && trialsCompleted >= baseline.minTrials,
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
    "  bun evals/spell-eval.ts --spell <id> --mode live --harness omp|agy [--private-cases <path>] [--receipts <a.json,b.json>] [--trials <n>] [--out <receipt.json>]",
    "",
    "Options:",
    "  --spell <id>             Spell ID under spells/<id>/spell.json (e.g. locust-swarm)",
    "  --mode dry-run|live      Execution mode (default: dry-run)",
    "  --harness omp|agy        Target harness for --mode live",
    "  --private-cases <path>   Optional held-out private case JSON (requires private: true)",
    "  --receipts <paths>       Comma-separated live cast receipt JSON files to grade in --mode live",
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

  const { exitCode, scorecard } = await runLiveEval({
    repoRoot,
    spellId,
    harness,
    privateCasesPath,
    receiptPaths,
    trials,
  });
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
