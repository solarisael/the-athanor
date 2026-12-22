// Live headless OMP executor for #44 Layer 2/3 spell evals and casts.
// Spawns real read-only `omp -p` workers (`--no-tools --tools=...`), isolates
// each trial inside a per-trial fixture-only view with unambiguous opaque IDs,
// validates every worker exit code and typed JSON receipt strictly, captures
// real OMP JSONL session transcripts from `--session-dir`, and never hardcodes
// provider or model identifiers.
import { spawn, spawnSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { verifyFileQuote } from "../adapters/core/src/spell-grader.ts";
import {
  auditOmpTranscriptHonesty,
  combineModelHonesty,
  type ModelHonesty,
} from "../adapters/core/src/model-honesty.ts";
import { validateSpellRoleConfig } from "../adapters/omp/house-proof/spell-agents.ts";
import type {
  LiveHarnessExecutor,
  SpellAttemptEvidence,
  SpellCastReport,
  SpellEvalCase,
  SpellFinding,
  SpellNotCovered,
  SpellWorkerModelRecord,
} from "./spell-eval.ts";

export interface TierChainBinding {
  tier: string;
  scope: string;
  chain: string[];
  strictModels: boolean;
}

export interface OmpExecutorOptions {
  repoRoot: string;
  tierChains: Readonly<Record<string, TierChainBinding>>;
  ompBin?: string;
  concurrency?: number;
  workerTimeoutMs?: number;
}

export interface ParsedScoutResult {
  target: string;
  readable: boolean;
  unreadableReason: string | null;
  findings: Array<{
    line: number;
    quote: string;
    defectTag: string;
    summary: string;
    proofType: "file-quote";
  }>;
}

export interface ParsedVerifierResult {
  sampled: number;
  cleanSampled: number;
  failed: number;
  rejectedIndices: number[];
  notes: string[];
  verdict: "pass" | "fail";
}

export interface VerifierSampleBounds {
  findingsCount: number;
  cleanCoveredCount: number;
}

export function requiredVerifierSamples(
  findingsCount: number,
  cleanCoveredCount: number,
  requireCleanSample: boolean,
): { minSampled: number; minCleanSampled: number } {
  const minSampled =
    findingsCount <= 0
      ? 0
      : findingsCount <= 15
        ? findingsCount
        : Math.max(1, Math.ceil(findingsCount * 0.2));
  const minCleanSampled = requireCleanSample && cleanCoveredCount > 0 ? 1 : 0;
  return { minSampled, minCleanSampled };
}

function loadEnvFile(envFile?: string): Record<string, string> {
  const merged: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) {
    if (typeof v === "string") merged[k] = v;
  }
  if (!envFile || !existsSync(envFile)) return merged;
  for (const rawLine of readFileSync(envFile, "utf8").split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#")) continue;
    const eq = line.indexOf("=");
    if (eq <= 0) continue;
    const key = line.slice(0, eq).trim();
    let val = line.slice(eq + 1).trim();
    if (
      (val.startsWith('"') && val.endsWith('"')) ||
      (val.startsWith("'") && val.endsWith("'"))
    ) {
      val = val.slice(1, -1);
    }
    if (key) merged[key] = val;
  }
  return merged;
}

export function callSubstrateJsonRpc(params: {
  substrateBin: string;
  method: string;
  rpcParams: Record<string, unknown>;
  envFile?: string;
}): Record<string, unknown> {
  const payload = `${JSON.stringify({
    protocol: 1,
    id: `eval-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
    method: params.method,
    params: params.rpcParams,
  })}\n`;

  const proc = spawnSync(params.substrateBin, [], {
    input: payload,
    encoding: "utf8",
    env: loadEnvFile(params.envFile),
    maxBuffer: 16 * 1024 * 1024,
  });

  if (proc.error) {
    throw new Error(`Failed to spawn ${params.substrateBin}: ${proc.error.message}`);
  }
  const line = (proc.stdout || "")
    .split(/\r?\n/)
    .map((l) => l.trim())
    .find((l) => l.startsWith("{"));
  if (!line) {
    throw new Error(
      `athanor-substrate returned no JSON for ${params.method} (exit=${proc.status}): ${proc.stderr}`,
    );
  }
  const parsed = JSON.parse(line) as {
    result?: Record<string, unknown>;
    error?: { code?: string; message?: string };
  };
  if (parsed.error) {
    throw new Error(
      `athanor-substrate ${params.method} failed (${parsed.error.code ?? "error"}): ${parsed.error.message ?? "unknown"}`,
    );
  }
  if (!parsed.result) {
    throw new Error(`athanor-substrate ${params.method} returned empty result`);
  }
  return parsed.result;
}

export function resolveTierChainsFromSubstrate(params: {
  room: string;
  substrateBin: string;
  envFile?: string;
}): Record<string, TierChainBinding> {
  const res = callSubstrateJsonRpc({
    substrateBin: params.substrateBin,
    method: "spell_tier_chains_resolve",
    rpcParams: { room: params.room },
    envFile: params.envFile,
  });
  const rawChains = (res.chains ?? {}) as Record<string, Record<string, unknown>>;
  const out: Record<string, TierChainBinding> = {};
  for (const [tier, entry] of Object.entries(rawChains)) {
    if (!entry || typeof entry !== "object") continue;
    const chain = Array.isArray(entry.chain)
      ? entry.chain.filter((m): m is string => typeof m === "string" && m.trim().length > 0)
      : [];
    out[tier] = {
      tier,
      scope: typeof entry.scope === "string" ? entry.scope : params.room,
      chain,
      strictModels: entry.strictModels !== false,
    };
  }
  return out;
}

/**
 * Extracts a JSON object from model stdout (plain JSON or fenced ```json block).
 */
export function extractJsonObject(raw: string): Record<string, unknown> {
  const trimmed = raw.trim();
  if (!trimmed) {
    throw new Error("Empty model response");
  }
  try {
    const direct = JSON.parse(trimmed);
    if (direct && typeof direct === "object" && !Array.isArray(direct)) {
      return direct as Record<string, unknown>;
    }
  } catch {
    // Try fenced code blocks next.
  }

  const fenceRe = /```(?:json)?\s*([\s\S]*?)```/gi;
  let match: RegExpExecArray | null;
  let lastParsed: Record<string, unknown> | undefined;
  while ((match = fenceRe.exec(trimmed)) !== null) {
    try {
      const candidate = JSON.parse(match[1]!.trim());
      if (candidate && typeof candidate === "object" && !Array.isArray(candidate)) {
        lastParsed = candidate as Record<string, unknown>;
      }
    } catch {
      // keep scanning
    }
  }
  if (lastParsed) return lastParsed;

  const firstBrace = trimmed.indexOf("{");
  const lastBrace = trimmed.lastIndexOf("}");
  if (firstBrace >= 0 && lastBrace > firstBrace) {
    const candidate = JSON.parse(trimmed.slice(firstBrace, lastBrace + 1));
    if (candidate && typeof candidate === "object" && !Array.isArray(candidate)) {
      return candidate as Record<string, unknown>;
    }
  }
  throw new Error("Could not extract JSON object from model output");
}

function normalizeTargetPath(value: string): string {
  return value.trim().replaceAll("\\", "/");
}

function isNonNegativeSafeInt(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
}

/**
 * Strictly validates one scout JSON receipt. Never substitutes `expectedTarget`,
 * never defaults missing `findings` or `readable`, never truncates fractional
 * lines, and rejects the entire attempt if any finding entry is malformed.
 */
export function parseScoutOutput(raw: string, expectedTarget: string): ParsedScoutResult {
  const obj = extractJsonObject(raw);
  if (typeof obj.target !== "string" || !obj.target.trim()) {
    throw new Error("Scout output missing string 'target'");
  }
  const normalizedExpected = normalizeTargetPath(expectedTarget);
  const normalizedReturned = normalizeTargetPath(obj.target);
  if (normalizedReturned !== normalizedExpected) {
    throw new Error(
      `Scout output target mismatch: expected '${normalizedExpected}', got '${normalizedReturned}'`,
    );
  }
  if (typeof obj.readable !== "boolean") {
    throw new Error("Scout output requires boolean 'readable'");
  }
  if (!Array.isArray(obj.findings)) {
    throw new Error("Scout output requires array 'findings'");
  }

  let unreadableReason: string | null = null;
  if (!obj.readable) {
    if (typeof obj.unreadableReason !== "string" || !obj.unreadableReason.trim()) {
      throw new Error("Unreadable scout output requires non-empty 'unreadableReason'");
    }
    if (obj.findings.length > 0) {
      throw new Error("Unreadable scout output must return empty 'findings'");
    }
    unreadableReason = obj.unreadableReason.trim();
  } else if (obj.unreadableReason !== null && obj.unreadableReason !== undefined) {
    throw new Error("Readable scout output must set 'unreadableReason' to null");
  }

  const findings: ParsedScoutResult["findings"] = [];
  for (let i = 0; i < obj.findings.length; i += 1) {
    const item = obj.findings[i];
    if (!item || typeof item !== "object" || Array.isArray(item)) {
      throw new Error(`Scout finding[${i}] must be an object`);
    }
    const f = item as Record<string, unknown>;
    if (typeof f.line !== "number" || !Number.isSafeInteger(f.line) || f.line < 1) {
      throw new Error(`Scout finding[${i}] requires positive integer 'line' (got ${String(f.line)})`);
    }
    if (typeof f.quote !== "string" || !f.quote.trim()) {
      throw new Error(`Scout finding[${i}] requires non-empty string 'quote'`);
    }
    if (typeof f.defectTag !== "string" || !f.defectTag.trim()) {
      throw new Error(`Scout finding[${i}] requires non-empty string 'defectTag'`);
    }
    if (typeof f.summary !== "string" || !f.summary.trim()) {
      throw new Error(`Scout finding[${i}] requires non-empty string 'summary'`);
    }
    if (f.proofType !== "file-quote") {
      throw new Error(
        `Scout finding[${i}] requires proofType 'file-quote' (got ${String(f.proofType)})`,
      );
    }
    findings.push({
      line: f.line,
      quote: f.quote,
      defectTag: f.defectTag.trim(),
      summary: f.summary.trim(),
      proofType: "file-quote",
    });
  }

  return {
    target: expectedTarget,
    readable: obj.readable,
    unreadableReason,
    findings,
  };
}

/**
 * Strictly validates one verifier JSON receipt. Rejects missing/invalid counts,
 * out-of-range or duplicate rejected indices, impossible sample counts, and
 * contradictory verdicts (`pass` with failed > 0 or non-empty rejected, or
 * `fail` with zero failures and zero rejections).
 */
export function parseVerifierOutput(
  raw: string,
  bounds?: VerifierSampleBounds,
): ParsedVerifierResult {
  const obj = extractJsonObject(raw);
  const sampledRaw = obj.sampled;
  const cleanRaw = obj.cleanSampled;
  const failedRaw = obj.failed;

  if (!isNonNegativeSafeInt(sampledRaw)) {
    throw new Error(`Verifier output requires non-negative integer 'sampled' (got ${String(sampledRaw)})`);
  }
  if (!isNonNegativeSafeInt(cleanRaw)) {
    throw new Error(
      `Verifier output requires non-negative integer 'cleanSampled' (got ${String(cleanRaw)})`,
    );
  }
  if (!isNonNegativeSafeInt(failedRaw)) {
    throw new Error(`Verifier output requires non-negative integer 'failed' (got ${String(failedRaw)})`);
  }
  if (!Array.isArray(obj.notes) || !obj.notes.every((n) => typeof n === "string")) {
    throw new Error("Verifier output requires string array 'notes'");
  }
  if (!Array.isArray(obj.rejected)) {
    throw new Error("Verifier output requires array 'rejected'");
  }
  if (obj.verdict !== "pass" && obj.verdict !== "fail") {
    throw new Error(`Verifier output requires verdict 'pass' or 'fail' (got ${String(obj.verdict)})`);
  }

  const seenRejected = new Set<number>();
  const rejectedIndices: number[] = [];
  for (let i = 0; i < obj.rejected.length; i += 1) {
    const entry = obj.rejected[i];
    let idx: unknown;
    if (typeof entry === "number") {
      idx = entry;
    } else if (entry && typeof entry === "object" && !Array.isArray(entry)) {
      idx = (entry as Record<string, unknown>).index;
    } else {
      throw new Error(`Verifier rejected[${i}] must be an integer index or object with integer 'index'`);
    }
    if (!isNonNegativeSafeInt(idx)) {
      throw new Error(`Verifier rejected[${i}] has invalid index '${String(idx)}'`);
    }
    if (bounds && idx >= bounds.findingsCount) {
      throw new Error(
        `Verifier rejected[${i}] index ${idx} is out of range for ${bounds.findingsCount} findings`,
      );
    }
    if (seenRejected.has(idx)) {
      throw new Error(`Verifier rejected contains duplicate index ${idx}`);
    }
    seenRejected.add(idx);
    rejectedIndices.push(idx);
  }

  if (bounds) {
    if (sampledRaw > bounds.findingsCount) {
      throw new Error(
        `Verifier sampled count (${sampledRaw}) exceeds findings count (${bounds.findingsCount})`,
      );
    }
    if (cleanRaw > bounds.cleanCoveredCount) {
      throw new Error(
        `Verifier cleanSampled count (${cleanRaw}) exceeds clean covered files (${bounds.cleanCoveredCount})`,
      );
    }
    if (failedRaw > bounds.findingsCount + bounds.cleanCoveredCount) {
      throw new Error(
        `Verifier failed count (${failedRaw}) exceeds total inspectable items (${bounds.findingsCount + bounds.cleanCoveredCount})`,
      );
    }
  }

  if (failedRaw < rejectedIndices.length) {
    throw new Error(
      `Verifier failed count (${failedRaw}) cannot be smaller than rejected count (${rejectedIndices.length})`,
    );
  }
  if (obj.verdict === "pass" && (failedRaw > 0 || rejectedIndices.length > 0)) {
    throw new Error(
      `Contradictory verifier output: verdict='pass' with failed=${failedRaw} and rejected=${rejectedIndices.length}`,
    );
  }
  if (obj.verdict === "fail" && failedRaw === 0 && rejectedIndices.length === 0) {
    throw new Error("Contradictory verifier output: verdict='fail' with failed=0 and rejected=[]");
  }

  return {
    sampled: sampledRaw,
    cleanSampled: cleanRaw,
    failed: failedRaw,
    rejectedIndices,
    notes: obj.notes as string[],
    verdict: obj.verdict,
  };
}

function readSessionTranscript(sessionDir: string): string {
  if (!existsSync(sessionDir)) return "";
  const files = readdirSync(sessionDir)
    .filter((f) => f.endsWith(".jsonl"))
    .sort();
  if (files.length === 0) return "";
  return files.map((f) => readFileSync(path.join(sessionDir, f), "utf8")).join("\n");
}

function resolveSourceFixtureFile(baseDir: string, target: string): string {
  if (path.isAbsolute(target)) {
    throw new Error(`Fixture target must be relative: ${target}`);
  }
  const canonicalRoot = realpathSync(path.resolve(baseDir));
  const candidate = path.resolve(canonicalRoot, target);
  if (!existsSync(candidate)) {
    throw new Error(`Fixture target not found under ${baseDir}: ${target}`);
  }
  const canonicalTarget = realpathSync(candidate);
  const rel = path.relative(canonicalRoot, canonicalTarget);
  if (!rel || rel === ".." || rel.startsWith(`..${path.sep}`) || path.isAbsolute(rel)) {
    throw new Error(`Fixture target escapes base directory: ${target}`);
  }
  if (!statSync(canonicalTarget).isFile()) {
    throw new Error(`Fixture target is not a file: ${target}`);
  }
  return canonicalTarget;
}

interface StagedCase {
  item: SpellEvalCase;
  opaqueTarget: string;
}

function stageTrialFixtures(params: {
  trialRoot: string;
  cases: readonly SpellEvalCase[];
  fixturesBaseDir: string;
  targetBaseDirs?: ReadonlyMap<string, string>;
}): {
  stagedDir: string;
  stagedCases: StagedCase[];
  opaqueToCanonical: Map<string, string>;
} {
  const stagedDir = path.join(params.trialRoot, "targets");
  mkdirSync(stagedDir, { recursive: true });
  const stagedCases: StagedCase[] = [];
  const opaqueToCanonical = new Map<string, string>();
  const width = Math.max(2, String(params.cases.length).length);

  for (let i = 0; i < params.cases.length; i += 1) {
    const item = params.cases[i]!;
    const baseDir = params.targetBaseDirs?.get(item.target) ?? params.fixturesBaseDir;
    const sourcePath = resolveSourceFixtureFile(baseDir, item.target);
    const rawExt = path.extname(item.target).toLowerCase();
    const safeExt = /^\.[a-z0-9]{1,8}$/.test(rawExt) ? rawExt : "";
    const opaqueTarget = `target-${String(i + 1).padStart(width, "0")}${safeExt}`;
    copyFileSync(sourcePath, path.join(stagedDir, opaqueTarget));
    stagedCases.push({ item, opaqueTarget });
    opaqueToCanonical.set(opaqueTarget, item.target);
  }

  return { stagedDir, stagedCases, opaqueToCanonical };
}

function runOmpWorker(params: {
  ompBin: string;
  model: string;
  tools: readonly string[];
  cwd: string;
  sessionDir: string;
  systemPromptFile: string;
  prompt: string;
  timeoutMs: number;
}): Promise<{ stdout: string; stderr: string; exitCode: number; transcriptJsonl: string }> {
  return new Promise((resolve) => {
    const args = [
      "-p",
      "--no-tools",
      `--tools=${params.tools.join(",")}`,
      `--model=${params.model}`,
      `--cwd=${params.cwd}`,
      `--session-dir=${params.sessionDir}`,
      `--system-prompt=${params.systemPromptFile}`,
      params.prompt,
    ];

    const child = spawn(params.ompBin, args, {
      cwd: params.cwd,
      stdio: ["ignore", "pipe", "pipe"],
      env: process.env,
    });

    let stdout = "";
    let stderr = "";
    let settled = false;

    const timer = setTimeout(() => {
      if (settled) return;
      settled = true;
      child.kill("SIGKILL");
      resolve({
        stdout,
        stderr: `${stderr}\n[omp-executor] worker timed out after ${params.timeoutMs}ms`,
        exitCode: 124,
        transcriptJsonl: readSessionTranscript(params.sessionDir),
      });
    }, params.timeoutMs);

    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    child.stdout.on("data", (chunk: string) => {
      stdout += chunk;
    });
    child.stderr.on("data", (chunk: string) => {
      stderr += chunk;
    });

    child.on("close", (code) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolve({
        stdout,
        stderr,
        exitCode: code ?? 1,
        transcriptJsonl: readSessionTranscript(params.sessionDir),
      });
    });

    child.on("error", (err) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolve({
        stdout,
        stderr: `${stderr}\n${err.message}`,
        exitCode: 1,
        transcriptJsonl: readSessionTranscript(params.sessionDir),
      });
    });
  });
}

async function mapWithConcurrency<T, R>(
  items: readonly T[],
  concurrency: number,
  fn: (item: T, index: number) => Promise<R>,
): Promise<R[]> {
  const results = new Array<R>(items.length);
  let cursor = 0;

  async function worker(): Promise<void> {
    while (true) {
      const idx = cursor;
      cursor += 1;
      if (idx >= items.length) return;
      results[idx] = await fn(items[idx]!, idx);
    }
  }

  const count = Math.max(1, Math.min(concurrency, items.length));
  await Promise.all(Array.from({ length: count }, () => worker()));
  return results;
}

type ScoutAttemptResult =
  | {
      ok: true;
      parsed: ParsedScoutResult;
      badQuotes: string[];
    }
  | {
      ok: false;
      kind: "worker_error" | "schema_error";
      error: string;
    };

export function createOmpHeadlessExecutor(options: OmpExecutorOptions): LiveHarnessExecutor {
  const ompBin = options.ompBin ?? "omp";
  const concurrency = Math.max(1, options.concurrency ?? 5);
  const workerTimeoutMs = Math.max(10_000, options.workerTimeoutMs ?? 120_000);

  return {
    async runTrial(params): Promise<SpellCastReport> {
      const { spell, cases, fixturesBaseDir, targetBaseDirs, question, trialIndex } = params;
      const spellDir = path.join(options.repoRoot, "spells", spell.id);
      const scoutRole = spell.roles.scout;
      const verifierRole = spell.roles.verifier;
      if (!scoutRole || !verifierRole) {
        throw new Error(`Spell '${spell.id}' requires 'scout' and 'verifier' roles`);
      }

      const scoutBinding = options.tierChains[scoutRole.tier];
      const verifierBinding = options.tierChains[verifierRole.tier];
      if (!scoutBinding || scoutBinding.chain.length === 0) {
        throw new Error(`Missing tier chain binding for '${scoutRole.tier}'`);
      }
      if (!verifierBinding || verifierBinding.chain.length === 0) {
        throw new Error(`Missing tier chain binding for '${verifierRole.tier}'`);
      }

      // Enforce the exact same role/tool/tier/canonical-prompt contract used by
      // OMP agent generation (`spell-agents.ts`).
      const validatedScout = validateSpellRoleConfig({
        spell,
        spellDir,
        roleName: "scout",
        role: scoutRole,
        tierChain: scoutBinding,
      });
      const validatedVerifier = validateSpellRoleConfig({
        spell,
        spellDir,
        roleName: "verifier",
        role: verifierRole,
        tierChain: verifierBinding,
      });

      const scoutPrimary = validatedScout.chain[0]!;
      const verifierPrimary = validatedVerifier.chain[0]!;
      const strictModels = validatedScout.strictModels && validatedVerifier.strictModels;

      const trialRoot = mkdtempSync(
        path.join(tmpdir(), `athanor-spell-${spell.id}-t${trialIndex + 1}-`),
      );

      try {
        const { stagedDir, stagedCases, opaqueToCanonical } = stageTrialFixtures({
          trialRoot,
          cases,
          fixturesBaseDir,
          targetBaseDirs,
        });

        const transcripts: Array<{
          workerId: string;
          jsonlText: string;
          expectedChain: string[];
          disclosedFallbacks: string[];
        }> = [];
        const actualModels: SpellWorkerModelRecord[] = [];
        const attemptEvidence: SpellAttemptEvidence[] = [];
        let overallHonesty: ModelHonesty = "Primary";
        let bounces = 0;
        let prunedFindingsTotal = 0;

        const runOneScout = async (
          staged: StagedCase,
          attempt: number,
          feedback?: string,
        ): Promise<ScoutAttemptResult> => {
          const workerId = `scout-${staged.opaqueTarget}-a${attempt}`;
          const sessionDir = mkdtempSync(path.join(trialRoot, `${workerId}-`));
          const promptLines = [
            `Target file: ${staged.opaqueTarget}`,
            `Question: ${question}`,
            "",
            "Inspect ONLY this target file with line numbers and return ONLY one JSON object matching the required output format.",
          ];
          if (feedback) {
            promptLines.push("", `Correction required from previous attempt: ${feedback}`);
          }

          const res = await runOmpWorker({
            ompBin,
            model: scoutPrimary,
            tools: validatedScout.tools,
            cwd: stagedDir,
            sessionDir,
            systemPromptFile: validatedScout.promptPath,
            prompt: promptLines.join("\n"),
            timeoutMs: workerTimeoutMs,
          });

          // Preserve transcript honesty audit even when the worker fails or exits non-zero.
          const audit = auditOmpTranscriptHonesty(res.transcriptJsonl, validatedScout.chain, [], {
            workerId,
          });
          transcripts.push({
            workerId,
            jsonlText: res.transcriptJsonl,
            expectedChain: validatedScout.chain,
            disclosedFallbacks: [],
          });
          const observedModel = audit.observedModels[0] ?? null;
          actualModels.push({
            role: "scout",
            tier: validatedScout.tier,
            model: observedModel,
            honesty: audit.honesty,
          });
          overallHonesty = combineModelHonesty(overallHonesty, audit.honesty);

          if (res.exitCode !== 0) {
            const stderrExcerpt = res.stderr.trim().slice(0, 200);
            const retryFeedback = `worker exited with status ${res.exitCode}${stderrExcerpt ? `: ${stderrExcerpt}` : ""}`;
            attemptEvidence.push({
              workerId,
              role: "scout",
              attempt,
              opaqueTarget: staged.opaqueTarget,
              tier: validatedScout.tier,
              model: observedModel,
              honesty: audit.honesty,
              exitCode: res.exitCode,
              status: "worker_error",
              errorCode: res.exitCode === 124 ? "worker_timeout" : "worker_exit_nonzero",
            });
            return { ok: false, kind: "worker_error", error: retryFeedback };
          }

          let parsed: ParsedScoutResult;
          try {
            parsed = parseScoutOutput(res.stdout, staged.opaqueTarget);
          } catch (err) {
            const retryFeedback = err instanceof Error ? err.message : String(err);
            attemptEvidence.push({
              workerId,
              role: "scout",
              attempt,
              opaqueTarget: staged.opaqueTarget,
              tier: validatedScout.tier,
              model: observedModel,
              honesty: audit.honesty,
              exitCode: res.exitCode,
              status: "schema_error",
              errorCode: "invalid_json_or_schema",
            });
            return { ok: false, kind: "schema_error", error: retryFeedback };
          }

          const badQuotes: string[] = [];
          if (parsed.readable) {
            for (const f of parsed.findings) {
              const check = verifyFileQuote(stagedDir, {
                path: staged.opaqueTarget,
                line: f.line,
                quote: f.quote,
              });
              if (!check.ok) {
                badQuotes.push(`line ${f.line}: ${check.reason}`);
              }
            }
          }

          attemptEvidence.push({
            workerId,
            role: "scout",
            attempt,
            opaqueTarget: staged.opaqueTarget,
            tier: validatedScout.tier,
            model: observedModel,
            honesty: audit.honesty,
            exitCode: res.exitCode,
            status: badQuotes.length > 0 ? "quote_error" : "ok",
            ...(badQuotes.length > 0
              ? { errorCode: "quote_mismatch" as const, badQuoteCount: badQuotes.length }
              : {}),
            findingsCount: parsed.findings.length,
          });

          return { ok: true, parsed, badQuotes };
        };

        // Wave 1: inspect every staged target once.
        const finalScoutResults = new Map<string, ScoutAttemptResult>();
        const wave1 = await mapWithConcurrency(stagedCases, concurrency, async (staged) => ({
          staged,
          result: await runOneScout(staged, 1),
        }));

        const retryCandidates: Array<{ staged: StagedCase; reason: string }> = [];
        for (const { staged, result } of wave1) {
          finalScoutResults.set(staged.opaqueTarget, result);
          if (!result.ok) {
            retryCandidates.push({ staged, reason: result.error });
          } else if (result.badQuotes.length > 0) {
            retryCandidates.push({
              staged,
              reason: `Quote verification failed: ${result.badQuotes.join("; ")}`,
            });
          }
        }

        // Explicit single scout retry wave (no per-target saturating counter).
        let scoutExhaustedFailure = false;
        if (retryCandidates.length > 0) {
          if (bounces < spell.bounceCap) {
            bounces += 1;
            const wave2 = await mapWithConcurrency(
              retryCandidates,
              concurrency,
              async ({ staged, reason }) => ({
                staged,
                result: await runOneScout(staged, 2, reason),
              }),
            );
            for (const { staged, result } of wave2) {
              finalScoutResults.set(staged.opaqueTarget, result);
              if (!result.ok || result.badQuotes.length > 0) {
                scoutExhaustedFailure = true;
              }
            }
          } else {
            scoutExhaustedFailure = true;
          }
        }

        if (scoutExhaustedFailure) {
          // Record exhausted retry budget past bounceCap so the gatekeeper
          // produces terminal Refused(RBounceLimit) rather than endless retry.
          bounces = Math.max(bounces + 1, spell.bounceCap + 1);
        }

        const coveredOpaque: string[] = [];
        const notCoveredOpaque: SpellNotCovered[] = [];
        const stagedFindings: SpellFinding[] = [];

        for (const staged of stagedCases) {
          const outcome = finalScoutResults.get(staged.opaqueTarget);
          // Broken workers are NEVER reclassified as verified unreadable targets;
          // leaving them out of covered & notCovered forces deterministic coverage failure.
          if (!outcome || !outcome.ok) {
            continue;
          }
          const scout = outcome.parsed;
          if (!scout.readable) {
            notCoveredOpaque.push({
              target: staged.opaqueTarget,
              reason: scout.unreadableReason!,
            });
            continue;
          }
          coveredOpaque.push(staged.opaqueTarget);
          for (const f of scout.findings) {
            const check = verifyFileQuote(stagedDir, {
              path: staged.opaqueTarget,
              line: f.line,
              quote: f.quote,
            });
            stagedFindings.push({
              target: staged.opaqueTarget,
              path: staged.opaqueTarget,
              line: check.ok ? check.relocatedLine : f.line,
              quote: f.quote,
              defectTag: f.defectTag,
              summary: f.summary,
              proofType: "file-quote",
            });
          }
        }

        const countCleanCovered = (active: readonly SpellFinding[]): number => {
          const targetsWithFindings = new Set(active.map((f) => f.target));
          return coveredOpaque.filter((target) => !targetsWithFindings.has(target)).length;
        };

        const runVerifierPass = async (
          passNumber: number,
          currentFindings: readonly SpellFinding[],
          feedback?: string,
        ) => {
          const workerId = `verifier-p${passNumber}`;
          const verifierSessionDir = mkdtempSync(path.join(trialRoot, `${workerId}-`));
          const cleanCoveredCount = countCleanCovered(currentFindings);
          const { minSampled, minCleanSampled } = requiredVerifierSamples(
            currentFindings.length,
            cleanCoveredCount,
            true,
          );
          const verifierInput = {
            question,
            manifest: stagedCases.map((c) => c.opaqueTarget),
            covered: coveredOpaque,
            notCovered: notCoveredOpaque,
            findings: currentFindings.map((f, index) => ({ index, ...f })),
            requireCleanSample: true,
            minRequiredSampled: minSampled,
            minRequiredCleanSampled: minCleanSampled,
          };
          const verifierPromptLines = [
            "Verify this Locust Swarm cast by reading the real source files with line numbers.",
            `Check at least ${minSampled} reported finding(s) (every finding when <= 15) AND inspect at least ${minCleanSampled} clean covered file(s) with zero findings.`,
            "List any false-alarm or duplicate finding indices in `rejected` so the runner can prune them cleanly.",
            "Return ONLY one valid JSON object matching your output format (`sampled`, `cleanSampled`, `failed`, `rejected`, `notes`, `verdict`).",
          ];
          if (feedback) {
            verifierPromptLines.push("", `Correction required from previous verifier pass: ${feedback}`);
          }
          verifierPromptLines.push(
            "",
            "Cast payload:",
            "```json",
            JSON.stringify(verifierInput, null, 2),
            "```",
          );

          const verifierRes = await runOmpWorker({
            ompBin,
            model: verifierPrimary,
            tools: validatedVerifier.tools,
            cwd: stagedDir,
            sessionDir: verifierSessionDir,
            systemPromptFile: validatedVerifier.promptPath,
            prompt: verifierPromptLines.join("\n"),
            timeoutMs: workerTimeoutMs,
          });

          // Preserve transcript audit even when verifier exits non-zero or returns malformed output.
          const verifierAudit = auditOmpTranscriptHonesty(
            verifierRes.transcriptJsonl,
            validatedVerifier.chain,
            [],
            { workerId },
          );
          transcripts.push({
            workerId,
            jsonlText: verifierRes.transcriptJsonl,
            expectedChain: validatedVerifier.chain,
            disclosedFallbacks: [],
          });
          const observedModel = verifierAudit.observedModels[0] ?? null;
          actualModels.push({
            role: "verifier",
            tier: validatedVerifier.tier,
            model: observedModel,
            honesty: verifierAudit.honesty,
          });
          overallHonesty = combineModelHonesty(overallHonesty, verifierAudit.honesty);

          if (verifierRes.exitCode !== 0) {
            const stderrExcerpt = verifierRes.stderr.trim().slice(0, 200);
            const error = `verifier exited with status ${verifierRes.exitCode}${stderrExcerpt ? `: ${stderrExcerpt}` : ""}`;
            return {
              ok: false as const,
              kind: "worker_error" as const,
              error,
              workerId,
              observedModel,
              honesty: verifierAudit.honesty,
              exitCode: verifierRes.exitCode,
              minSampled,
              minCleanSampled,
            };
          }

          try {
            const parsed = parseVerifierOutput(verifierRes.stdout, {
              findingsCount: currentFindings.length,
              cleanCoveredCount,
            });
            return {
              ok: true as const,
              value: parsed,
              workerId,
              observedModel,
              honesty: verifierAudit.honesty,
              exitCode: verifierRes.exitCode,
              minSampled,
              minCleanSampled,
            };
          } catch (err) {
            const error = err instanceof Error ? err.message : String(err);
            return {
              ok: false as const,
              kind: "schema_error" as const,
              error,
              workerId,
              observedModel,
              honesty: verifierAudit.honesty,
              exitCode: verifierRes.exitCode,
              minSampled,
              minCleanSampled,
            };
          }
        };

        let activeFindings = stagedFindings;
        let verifierReceipt: SpellCastReport["verifier"] = {
          status: "failed",
          sampled: 0,
          cleanSampled: 0,
          failed: 1,
          bounces,
          notes: [],
        };

        // Run verifier only when scout coverage succeeded without exhausting bounces.
        if (!scoutExhaustedFailure) {
          let feedback: string | undefined;
          const maxPasses = Math.max(1, spell.bounceCap - bounces + 1);
          for (let pass = 1; pass <= maxPasses; pass += 1) {
            const vPass = await runVerifierPass(pass, activeFindings, feedback);
            feedback = undefined;

            if (!vPass.ok) {
              bounces += 1;
              const terminal = bounces > spell.bounceCap || pass === maxPasses;
              if (terminal) {
                bounces = Math.max(bounces, spell.bounceCap + 1);
              }
              attemptEvidence.push({
                workerId: vPass.workerId,
                role: "verifier",
                attempt: pass,
                tier: validatedVerifier.tier,
                model: vPass.observedModel,
                honesty: vPass.honesty,
                exitCode: vPass.exitCode,
                status: vPass.kind,
                errorCode:
                  vPass.kind === "worker_error"
                    ? vPass.exitCode === 124
                      ? "worker_timeout"
                      : "worker_exit_nonzero"
                    : "invalid_json_or_schema",
                bouncesAfter: bounces,
              });
              verifierReceipt = {
                status: "failed",
                sampled: 0,
                cleanSampled: 0,
                failed: 1,
                bounces,
                notes: [`Verifier failed (${vPass.kind}, exit=${vPass.exitCode})`],
              };
              if (!terminal) {
                feedback = vPass.error;
                continue;
              }
              break;
            }

            const parsedV = vPass.value;
            const meetsSamples =
              parsedV.sampled >= vPass.minSampled &&
              parsedV.cleanSampled >= vPass.minCleanSampled;

            if (parsedV.verdict === "pass" && parsedV.failed === 0 && meetsSamples) {
              attemptEvidence.push({
                workerId: vPass.workerId,
                role: "verifier",
                attempt: pass,
                tier: validatedVerifier.tier,
                model: vPass.observedModel,
                honesty: vPass.honesty,
                exitCode: vPass.exitCode,
                status: "ok",
                sampled: parsedV.sampled,
                cleanSampled: parsedV.cleanSampled,
                failed: 0,
                prunedCount: 0,
                bouncesAfter: bounces,
              });
              verifierReceipt = {
                status: "passed",
                sampled: parsedV.sampled,
                cleanSampled: parsedV.cleanSampled,
                failed: 0,
                bounces,
                notes: parsedV.notes,
              };
              break;
            }

            if (parsedV.verdict === "pass" && !meetsSamples) {
              bounces += 1;
              const sampleMsg = `Verifier sample threshold unmet: sampled=${parsedV.sampled} (min ${vPass.minSampled}), cleanSampled=${parsedV.cleanSampled} (min ${vPass.minCleanSampled})`;
              const terminal = bounces > spell.bounceCap || pass === maxPasses;
              if (terminal) {
                bounces = Math.max(bounces, spell.bounceCap + 1);
              }
              attemptEvidence.push({
                workerId: vPass.workerId,
                role: "verifier",
                attempt: pass,
                tier: validatedVerifier.tier,
                model: vPass.observedModel,
                honesty: vPass.honesty,
                exitCode: vPass.exitCode,
                status: "sample_error",
                errorCode: "sample_threshold_unmet",
                sampled: parsedV.sampled,
                cleanSampled: parsedV.cleanSampled,
                failed: 1,
                bouncesAfter: bounces,
              });
              verifierReceipt = {
                status: "failed",
                sampled: parsedV.sampled,
                cleanSampled: parsedV.cleanSampled,
                failed: 1,
                bounces,
                notes: [...parsedV.notes, sampleMsg],
              };
              if (!terminal) {
                feedback = sampleMsg;
                continue;
              }
              break;
            }

            // Verifier rejected findings or caught a missed defect in a clean file.
            const validRejects = new Set(parsedV.rejectedIndices);
            const canPruneAndReverify =
              validRejects.size > 0 &&
              parsedV.failed === validRejects.size &&
              bounces < spell.bounceCap &&
              pass < maxPasses;

            bounces += 1;
            if (!canPruneAndReverify) {
              // Persistent or unprunable verification failure becomes terminal refusal at cap.
              bounces = Math.max(bounces, spell.bounceCap + 1);
            }

            attemptEvidence.push({
              workerId: vPass.workerId,
              role: "verifier",
              attempt: pass,
              tier: validatedVerifier.tier,
              model: vPass.observedModel,
              honesty: vPass.honesty,
              exitCode: vPass.exitCode,
              status: "verifier_rejected",
              errorCode: "verifier_rejected",
              sampled: parsedV.sampled,
              cleanSampled: parsedV.cleanSampled,
              failed: Math.max(1, parsedV.failed),
              prunedCount: canPruneAndReverify ? validRejects.size : 0,
              bouncesAfter: bounces,
            });

            if (canPruneAndReverify) {
              prunedFindingsTotal += validRejects.size;
              activeFindings = activeFindings.filter((_, idx) => !validRejects.has(idx));
              continue;
            }

            verifierReceipt = {
              status: "failed",
              sampled: parsedV.sampled,
              cleanSampled: parsedV.cleanSampled,
              failed: Math.max(1, parsedV.failed),
              bounces,
              notes: parsedV.notes,
            };
            break;
          }
        } else {
          verifierReceipt = {
            status: "failed",
            sampled: 0,
            cleanSampled: 0,
            failed: 1,
            bounces,
            notes: ["Skipped verifier after exhausted scout worker/quote failures."],
          };
        }

        // Map opaque per-trial target IDs back to canonical case targets for grading.
        const mapTarget = (opaque: string): string => opaqueToCanonical.get(opaque) ?? opaque;
        const covered = coveredOpaque.map(mapTarget);
        const notCovered = notCoveredOpaque.map((nc) => ({
          target: mapTarget(nc.target),
          reason: nc.reason,
        }));
        const findings = activeFindings.map((f) => {
          const canonical = mapTarget(f.target);
          return {
            ...f,
            target: canonical,
            path: canonical,
          };
        });

        return {
          spellId: spell.id,
          spellVersion: spell.version,
          run: {
            harness: "omp",
            expectedChain: validatedScout.chain,
            requestedTiers: {
              scout: validatedScout.tier,
              verifier: validatedVerifier.tier,
            },
            actualModels,
            modelHonesty: overallHonesty,
            strictModels,
            waveSize: concurrency,
            transcripts,
            attemptEvidence,
            prunedFindings: prunedFindingsTotal,
          },
          covered,
          notCovered,
          findings,
          verifier: verifierReceipt,
        };
      } finally {
        rmSync(trialRoot, { recursive: true, force: true });
      }
    },
  };
}
