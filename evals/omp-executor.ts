// Live headless OMP executor for #44 Layer 2/3 spell evals and casts.
// Spawns real read-only `omp -p` workers (`--no-tools --tools=...`), captures
// real OMP JSONL session transcripts from `--session-dir`, verifies mechanical
// quotes deterministically, and never hardcodes provider or model identifiers.
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { verifyFileQuote } from "../adapters/core/src/spell-grader.ts";
import {
  auditOmpTranscriptHonesty,
  combineModelHonesty,
  type ModelHonesty,
} from "../adapters/core/src/model-honesty.ts";
import type {
  LiveHarnessExecutor,
  SpellCastReport,
  SpellEvalCase,
  SpellFinding,
  SpellNotCovered,
  SpellSpec,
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

interface ParsedScoutResult {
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

interface ParsedVerifierResult {
  sampled: number;
  cleanSampled: number;
  failed: number;
  rejectedIndices: number[];
  notes: string[];
  verdict: "pass" | "fail";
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
  throw new Error(`Could not extract JSON object from model output: ${trimmed.slice(0, 200)}`);
}

export function parseScoutOutput(raw: string, expectedTarget: string): ParsedScoutResult {
  const obj = extractJsonObject(raw);
  const readable = obj.readable !== false;
  const unreadableReason =
    typeof obj.unreadableReason === "string" && obj.unreadableReason.trim()
      ? obj.unreadableReason.trim()
      : null;

  const rawFindings = Array.isArray(obj.findings) ? obj.findings : [];
  const findings: ParsedScoutResult["findings"] = [];
  for (const item of rawFindings) {
    if (!item || typeof item !== "object" || Array.isArray(item)) continue;
    const f = item as Record<string, unknown>;
    const line = typeof f.line === "number" ? Math.trunc(f.line) : Number(f.line);
    const quote = typeof f.quote === "string" ? f.quote : "";
    const defectTag = typeof f.defectTag === "string" ? f.defectTag.trim() : "";
    const summary = typeof f.summary === "string" ? f.summary.trim() : "";
    if (!Number.isInteger(line) || line < 1 || !quote.trim() || !defectTag || !summary) {
      continue;
    }
    findings.push({
      line,
      quote,
      defectTag,
      summary,
      proofType: "file-quote",
    });
  }

  return {
    target: expectedTarget,
    readable,
    unreadableReason,
    findings,
  };
}

export function parseVerifierOutput(raw: string): ParsedVerifierResult {
  const obj = extractJsonObject(raw);
  const sampledRaw = obj.sampled ?? obj.sampledFindings;
  const cleanRaw = obj.cleanSampled ?? obj.sampledClean;
  const failedRaw = obj.failed;
  const sampled = typeof sampledRaw === "number" && Number.isInteger(sampledRaw) && sampledRaw >= 0
    ? sampledRaw
    : 0;
  const cleanSampled = typeof cleanRaw === "number" && Number.isInteger(cleanRaw) && cleanRaw >= 0
    ? cleanRaw
    : 0;
  const failed = typeof failedRaw === "number" && Number.isInteger(failedRaw) && failedRaw >= 0
    ? failedRaw
    : 0;
  const notes = Array.isArray(obj.notes)
    ? obj.notes.filter((n): n is string => typeof n === "string")
    : [];
  const rejectedIndices: number[] = [];
  if (Array.isArray(obj.rejected)) {
    for (const entry of obj.rejected) {
      if (typeof entry === "number" && Number.isInteger(entry) && entry >= 0) {
        rejectedIndices.push(entry);
      } else if (entry && typeof entry === "object" && !Array.isArray(entry)) {
        const idx = (entry as Record<string, unknown>).index;
        if (typeof idx === "number" && Number.isInteger(idx) && idx >= 0) {
          rejectedIndices.push(idx);
        }
      }
    }
  }
  const verdict = obj.verdict === "pass" && failed === 0 ? "pass" : "fail";
  return { sampled, cleanSampled, failed, rejectedIndices, notes, verdict };
}

function readSessionTranscript(sessionDir: string): string {
  if (!existsSync(sessionDir)) return "";
  const files = readdirSync(sessionDir)
    .filter((f) => f.endsWith(".jsonl"))
    .sort();
  if (files.length === 0) return "";
  return files.map((f) => readFileSync(path.join(sessionDir, f), "utf8")).join("\n");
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

export function createOmpHeadlessExecutor(options: OmpExecutorOptions): LiveHarnessExecutor {
  const ompBin = options.ompBin ?? "omp";
  const concurrency = Math.max(1, options.concurrency ?? 5);
  const workerTimeoutMs = Math.max(10_000, options.workerTimeoutMs ?? 120_000);

  return {
    async runTrial(params): Promise<SpellCastReport> {
      const { spell, cases, fixturesBaseDir, question, trialIndex } = params;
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

      const scoutPromptFile = path.resolve(spellDir, scoutRole.promptFile);
      const verifierPromptFile = path.resolve(spellDir, verifierRole.promptFile);
      const scoutPrimary = scoutBinding.chain[0]!;
      const verifierPrimary = verifierBinding.chain[0]!;
      const strictModels = scoutBinding.strictModels && verifierBinding.strictModels;

      const trialRoot = mkdtempSync(
        path.join(tmpdir(), `athanor-spell-${spell.id}-t${trialIndex + 1}-`),
      );

      try {
        const transcripts: Array<{
          workerId: string;
          jsonlText: string;
          expectedChain: string[];
          disclosedFallbacks: string[];
        }> = [];
        const actualModels: SpellWorkerModelRecord[] = [];
        let overallHonesty: ModelHonesty = "Primary";
        const covered: string[] = [];
        const notCovered: SpellNotCovered[] = [];
        const findings: SpellFinding[] = [];
        let bounces = 0;

        const runOneScout = async (item: SpellEvalCase, attempt: number, feedback?: string) => {
          const workerId = `scout-${item.id}-a${attempt}`;
          const sessionDir = mkdtempSync(path.join(trialRoot, `${workerId}-`));
          const promptLines = [
            `Target file: ${item.target}`,
            `Question: ${question}`,
            "",
            "Inspect ONLY this target file with line numbers and return ONLY one JSON object matching the required output format.",
          ];
          if (feedback) {
            promptLines.push("", `Correction required from mechanical check: ${feedback}`);
          }

          const res = await runOmpWorker({
            ompBin,
            model: scoutPrimary,
            tools: scoutRole.tools,
            cwd: fixturesBaseDir,
            sessionDir,
            systemPromptFile: scoutPromptFile,
            prompt: promptLines.join("\n"),
            timeoutMs: workerTimeoutMs,
          });

          const audit = auditOmpTranscriptHonesty(res.transcriptJsonl, scoutBinding.chain, [], {
            workerId,
          });
          transcripts.push({
            workerId,
            jsonlText: res.transcriptJsonl,
            expectedChain: scoutBinding.chain,
            disclosedFallbacks: [],
          });
          actualModels.push({
            role: "scout",
            tier: scoutRole.tier,
            model: audit.observedModels[0] ?? null,
            honesty: audit.honesty,
          });
          overallHonesty = combineModelHonesty(overallHonesty, audit.honesty);

          return { res, parsed: (() => {
            try {
              return { ok: true as const, value: parseScoutOutput(res.stdout, item.target) };
            } catch (err) {
              return {
                ok: false as const,
                error: err instanceof Error ? err.message : String(err),
              };
            }
          })() };
        };

        const scoutOutcomes = await mapWithConcurrency(cases, concurrency, async (item) => {
          let outcome = await runOneScout(item, 1);

          // Bounded mechanical retry within bounceCap if JSON parsing or file-quote verification failed.
          const needsMechanicalRetry = (): string | null => {
            if (!outcome.parsed.ok) return `Invalid JSON output: ${outcome.parsed.error}`;
            if (!outcome.parsed.value.readable) return null;
            const badQuotes: string[] = [];
            for (const f of outcome.parsed.value.findings) {
              const check = verifyFileQuote(fixturesBaseDir, {
                path: item.target,
                line: f.line,
                quote: f.quote,
              });
              if (!check.ok) {
                badQuotes.push(`line ${f.line}: ${check.reason}`);
              }
            }
            return badQuotes.length > 0 ? badQuotes.join("; ") : null;
          };

          const retryReason = needsMechanicalRetry();
          if (retryReason && spell.bounceCap > 0) {
            bounces = Math.min(spell.bounceCap, bounces + 1);
            outcome = await runOneScout(item, 2, retryReason);
          }

          return { item, outcome };
        });

        for (const { item, outcome } of scoutOutcomes) {
          if (!outcome.parsed.ok) {
            notCovered.push({
              target: item.target,
              reason: `scout failed to return valid JSON: ${outcome.parsed.error}`,
            });
            continue;
          }
          const scout = outcome.parsed.value;
          if (!scout.readable) {
            notCovered.push({
              target: item.target,
              reason: scout.unreadableReason ?? "unreadable or binary target",
            });
            continue;
          }
          covered.push(item.target);
          for (const f of scout.findings) {
            const check = verifyFileQuote(fixturesBaseDir, {
              path: item.target,
              line: f.line,
              quote: f.quote,
            });
            findings.push({
              target: item.target,
              path: item.target,
              line: check.ok ? check.relocatedLine : f.line,
              quote: f.quote,
              defectTag: f.defectTag,
              summary: f.summary,
              proofType: "file-quote",
            });
          }
        }

        // Dispatch independent semantic verifier on verifier-sharp tier chain,
        // supporting bounded prune-and-reverify bounces up to spell.bounceCap.
        const runVerifierPass = async (passNumber: number, currentFindings: readonly SpellFinding[]) => {
          const workerId = `verifier-p${passNumber}`;
          const verifierSessionDir = mkdtempSync(path.join(trialRoot, `${workerId}-`));
          const verifierInput = {
            question,
            manifest: cases.map((c) => c.target),
            covered,
            notCovered,
            findings: currentFindings.map((f, index) => ({ index, ...f })),
            requireCleanSample: true,
          };
          const verifierPrompt = [
            "Verify this Locust Swarm cast by reading the real source files with line numbers.",
            "Check every reported finding (for small casts <= 15 findings) AND inspect 1-2 clean covered files with zero findings.",
            "List any false-alarm or duplicate finding indices in `rejected` so the runner can prune them cleanly.",
            "Return ONLY one valid JSON object matching your output format (`sampled`, `cleanSampled`, `failed`, `rejected`, `notes`, `verdict`).",
            "",
            "Cast payload:",
            "```json",
            JSON.stringify(verifierInput, null, 2),
            "```",
          ].join("\n");

          const verifierRes = await runOmpWorker({
            ompBin,
            model: verifierPrimary,
            tools: verifierRole.tools,
            cwd: fixturesBaseDir,
            sessionDir: verifierSessionDir,
            systemPromptFile: verifierPromptFile,
            prompt: verifierPrompt,
            timeoutMs: workerTimeoutMs,
          });

          const verifierAudit = auditOmpTranscriptHonesty(
            verifierRes.transcriptJsonl,
            verifierBinding.chain,
            [],
            { workerId },
          );
          transcripts.push({
            workerId,
            jsonlText: verifierRes.transcriptJsonl,
            expectedChain: verifierBinding.chain,
            disclosedFallbacks: [],
          });
          actualModels.push({
            role: "verifier",
            tier: verifierRole.tier,
            model: verifierAudit.observedModels[0] ?? null,
            honesty: verifierAudit.honesty,
          });
          overallHonesty = combineModelHonesty(overallHonesty, verifierAudit.honesty);

          try {
            return { ok: true as const, value: parseVerifierOutput(verifierRes.stdout) };
          } catch (err) {
            return {
              ok: false as const,
              error: err instanceof Error ? err.message : String(err),
            };
          }
        };

        let activeFindings = findings;
        let verifierReceipt: SpellCastReport["verifier"] = {
          status: "failed",
          sampled: 0,
          cleanSampled: 0,
          failed: 1,
          bounces,
          notes: [],
        };

        for (let pass = 1; pass <= spell.bounceCap + 1; pass += 1) {
          const vPass = await runVerifierPass(pass, activeFindings);
          if (!vPass.ok) {
            verifierReceipt = {
              status: "failed",
              sampled: 0,
              cleanSampled: 0,
              failed: 1,
              bounces,
              notes: [`Verifier returned invalid JSON: ${vPass.error}`],
            };
            break;
          }

          const parsedV = vPass.value;
          const validRejects = new Set(
            parsedV.rejectedIndices.filter((idx) => idx >= 0 && idx < activeFindings.length),
          );

          if (parsedV.verdict === "pass" && parsedV.failed === 0) {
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

          if (validRejects.size > 0 && bounces < spell.bounceCap) {
            bounces += 1;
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

        return {
          spellId: spell.id,
          spellVersion: spell.version,
          run: {
            harness: "omp",
            expectedChain: scoutBinding.chain,
            requestedTiers: {
              scout: scoutRole.tier,
              verifier: verifierRole.tier,
            },
            actualModels,
            modelHonesty: overallHonesty,
            strictModels,
            waveSize: concurrency,
            transcripts,
          },
          covered,
          notCovered,
          findings: activeFindings,
          verifier: verifierReceipt,
        };
      } finally {
        rmSync(trialRoot, { recursive: true, force: true });
      }
    },
  };
}
