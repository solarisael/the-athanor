// Harness-agnostic Layer 1 Model Honesty verifier (#44).
// Implements the monotone 4-state honesty lattice and real OMP JSONL transcript
// auditing (catching Kerf 20 Nov silent fallbacks with exact line numbers).
import { readFileSync } from "node:fs";

export type ModelHonesty =
  | "Primary"
  | "DisclosedFallback"
  | "Unverifiable"
  | "SilentFallback";

export type SpellHarness = "omp" | "antigravity" | "other";

export interface ModelHonestyViolation {
  kind:
    | "silent-fallback"
    | "out-of-chain"
    | "unverifiable"
    | "malformed-transcript";
  reason: string;
  line?: number;
  model?: string;
}

export interface ModelHonestyFallbackEvent {
  line?: number;
  model: string;
  inChain: boolean;
  disclosed: boolean;
  resolvedModelIsFallback?: boolean;
  role?: string;
}

export interface TranscriptModelRecord {
  line: number;
  kind: "model_change" | "assistant_message" | "fallback_event";
  model?: string;
  provider?: string;
  modelId?: string;
  resolvedModelIsFallback: boolean;
  role?: string;
}

export interface OmpTranscriptCheckInput {
  jsonlText: string;
  expectedChain: readonly string[];
  disclosedFallbacks?: readonly string[];
  workerId?: string;
  transcriptPath?: string;
}

export interface VerifiableModelProof {
  /** External proof source identifier (never bare self-report). */
  source: string;
  /** Models confirmed to have executed. */
  observedModels: readonly string[];
  /** Whether the harness reported a fallback execution. */
  usedFallback?: boolean;
  /** Models explicitly marked as fallback executions by the harness. */
  fallbackModels?: readonly string[];
}

export interface WorkerModelReceipt {
  harness: SpellHarness;
  workerId?: string;
  expectedChain: string[];
  disclosedFallbacks: string[];
  observedModels: string[];
  honesty: ModelHonesty;
  transcriptPath?: string;
  records: TranscriptModelRecord[];
  fallbackEvents: ModelHonestyFallbackEvent[];
  violations: ModelHonestyViolation[];
}

export interface HarnessHonestyOptions {
  expectedChain: readonly string[];
  disclosedFallbacks?: readonly string[];
  /** Raw OMP JSONL transcript content. */
  transcriptJsonl?: string;
  /** Path to an OMP JSONL transcript file on disk. */
  transcriptPath?: string;
  /** Explicit verifiable execution proof (required for antigravity/other to leave Unverifiable). */
  verifiableProof?: VerifiableModelProof;
  workerId?: string;
}

const HONESTY_RANK: Record<ModelHonesty, number> = {
  Primary: 0,
  DisclosedFallback: 1,
  Unverifiable: 2,
  SilentFallback: 3,
};

/**
 * Monotone lattice join over ModelHonesty:
 *   SilentFallback > Unverifiable > DisclosedFallback > Primary
 *
 * SilentFallback is sticky and never clears when combined with clean workers.
 */
export function combineModelHonesty(
  a: ModelHonesty,
  b: ModelHonesty,
): ModelHonesty {
  return HONESTY_RANK[a] >= HONESTY_RANK[b] ? a : b;
}

/**
 * Reduces a collection of honesty states across workers.
 * An empty collection has no model-execution proof and returns Unverifiable.
 */
export function reduceModelHonesty(
  values: readonly ModelHonesty[],
): ModelHonesty {
  if (values.length === 0) return "Unverifiable";

  let acc: ModelHonesty = "Primary";
  for (const value of values) {
    acc = combineModelHonesty(acc, value);
  }
  return acc;
}

function cleanString(value: unknown): string | undefined {
  if (typeof value !== "string") return undefined;
  const trimmed = value.trim();
  return trimmed.length > 0 ? trimmed : undefined;
}

function normalizeList(items: readonly string[] | undefined): string[] {
  if (!items) return [];
  const out: string[] = [];
  for (const item of items) {
    const cleaned = cleanString(item);
    if (cleaned) out.push(cleaned);
  }
  return out;
}

function canonicalizeModel(
  provider: string | undefined,
  modelId: string | undefined,
): string | undefined {
  const m = cleanString(modelId);
  const p = cleanString(provider);
  if (!m) return undefined;
  if (m.includes("/")) return m;
  return p ? `${p}/${m}` : m;
}

/**
 * Matches an observed model identifier against a candidate model identifier.
 * When the observed model includes a provider (`provider/modelId`), exact match
 * is required so a provider swap can never masquerade as the expected model.
 * Only when an observed record omits provider (e.g. bare assistant `model`) may
 * it match the modelId suffix of a `provider/modelId` candidate.
 */
function modelMatches(observed: string, candidate: string): boolean {
  if (observed === candidate) return true;
  if (!observed.includes("/") && candidate.includes("/")) {
    const slash = candidate.indexOf("/");
    return candidate.slice(slash + 1) === observed;
  }
  return false;
}

function modelMatchesAny(
  observed: string,
  candidates: readonly string[],
): boolean {
  return candidates.some((candidate) => modelMatches(observed, candidate));
}

function asRecord(value: unknown): Record<string, unknown> | undefined {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    return undefined;
  }
  return value as Record<string, unknown>;
}

function extractTranscriptRecord(
  obj: Record<string, unknown>,
  line: number,
): TranscriptModelRecord | undefined {
  const type = cleanString(obj.type);

  if (type === "model_change") {
    const provider = cleanString(obj.provider);
    const modelId = cleanString(obj.modelId) ?? cleanString(obj.model);
    const model = canonicalizeModel(provider, modelId);
    const resolvedModelIsFallback = obj.resolvedModelIsFallback === true;
    const role = cleanString(obj.role);

    if (model || resolvedModelIsFallback) {
      return {
        line,
        kind: "model_change",
        model,
        provider,
        modelId,
        resolvedModelIsFallback,
        role,
      };
    }
    return undefined;
  }

  // Standard OMP session assistant message: { type: "message", message: { role: "assistant", provider, model } }
  // Also supports top-level { role: "assistant", ... } or { type: "assistant", ... }.
  const nestedMessage = asRecord(obj.message);
  const nestedRole = cleanString(nestedMessage?.role);
  const topRole = cleanString(obj.role);
  const isAssistant =
    (type === "message" && nestedRole === "assistant") ||
    topRole === "assistant" ||
    type === "assistant";

  if (isAssistant) {
    const source = nestedMessage ?? obj;
    const provider = cleanString(source.provider) ?? cleanString(obj.provider);
    const modelId =
      cleanString(source.modelId) ??
      cleanString(source.model) ??
      cleanString(obj.modelId) ??
      cleanString(obj.model);
    const model = canonicalizeModel(provider, modelId);
    const resolvedModelIsFallback =
      source.resolvedModelIsFallback === true ||
      obj.resolvedModelIsFallback === true;
    const role = cleanString(source.role) ?? topRole;

    if (model || resolvedModelIsFallback) {
      return {
        line,
        kind: "assistant_message",
        model,
        provider,
        modelId,
        resolvedModelIsFallback,
        role,
      };
    }
    return undefined;
  }

  // Defensive catch: any other JSONL entry carrying resolvedModelIsFallback: true.
  if (obj.resolvedModelIsFallback === true) {
    const provider = cleanString(obj.provider);
    const modelId = cleanString(obj.modelId) ?? cleanString(obj.model);
    const model = canonicalizeModel(provider, modelId);
    const role = cleanString(obj.role);
    return {
      line,
      kind: "fallback_event",
      model,
      provider,
      modelId,
      resolvedModelIsFallback: true,
      role,
    };
  }

  return undefined;
}

/**
 * Audits an OMP session JSONL transcript against an expected model chain and
 * disclosed fallback list.
 *
 * Detects the Kerf 20 Nov silent fallback class:
 * - `resolvedModelIsFallback: true` for a model not in `disclosedFallbacks`
 *   (or outside `expectedChain`) -> `SilentFallback` with exact 1-based line number.
 * - Non-primary model observed without disclosure or outside `expectedChain` -> `SilentFallback`.
 * - Fallback inside `expectedChain` AND disclosed in `disclosedFallbacks` -> `DisclosedFallback`.
 * - Only `expectedChain[0]` ran with no fallback -> `Primary`.
 * - Zero model records -> `Unverifiable`.
 */
export function auditOmpTranscriptHonesty(
  jsonlText: string,
  expectedChain: readonly string[],
  disclosedFallbacks: readonly string[] = [],
  meta?: { workerId?: string; transcriptPath?: string },
): WorkerModelReceipt {
  const chain = normalizeList(expectedChain);
  const disclosed = normalizeList(disclosedFallbacks);
  const records: TranscriptModelRecord[] = [];
  const fallbackEvents: ModelHonestyFallbackEvent[] = [];
  const violations: ModelHonestyViolation[] = [];
  const observedSet = new Set<string>();
  const malformedLines: number[] = [];

  const lines = jsonlText.split(/\r?\n/);
  for (let i = 0; i < lines.length; i += 1) {
    const lineNumber = i + 1;
    const raw = lines[i]?.trim();
    if (!raw) continue;

    let parsed: unknown;
    try {
      parsed = JSON.parse(raw);
    } catch (error) {
      malformedLines.push(lineNumber);
      violations.push({
        kind: "malformed-transcript",
        line: lineNumber,
        reason: `Malformed JSONL at line ${lineNumber}: ${error instanceof Error ? error.message : String(error)}`,
      });
      continue;
    }

    const obj = asRecord(parsed);
    if (!obj) {
      malformedLines.push(lineNumber);
      violations.push({
        kind: "malformed-transcript",
        line: lineNumber,
        reason: `Expected JSON object at transcript line ${lineNumber}`,
      });
      continue;
    }

    const record = extractTranscriptRecord(obj, lineNumber);
    if (record) {
      records.push(record);
      if (record.model) observedSet.add(record.model);
    }
  }

  if (records.length === 0) {
    violations.push({
      kind: "unverifiable",
      reason: "OMP transcript contains zero model records",
    });
    return {
      harness: "omp",
      workerId: meta?.workerId,
      expectedChain: chain,
      disclosedFallbacks: disclosed,
      observedModels: [],
      honesty: "Unverifiable",
      transcriptPath: meta?.transcriptPath,
      records,
      fallbackEvents,
      violations,
    };
  }

  if (chain.length === 0) {
    let honesty: ModelHonesty = "Unverifiable";
    for (const record of records) {
      if (record.resolvedModelIsFallback) {
        honesty = combineModelHonesty(honesty, "SilentFallback");
        const modelLabel = record.model ?? "<unknown>";
        fallbackEvents.push({
          line: record.line,
          model: modelLabel,
          inChain: false,
          disclosed: false,
          resolvedModelIsFallback: true,
          role: record.role,
        });
        violations.push({
          kind: "silent-fallback",
          line: record.line,
          model: record.model,
          reason: `Silent fallback to ${modelLabel} at transcript line ${record.line} with empty expectedChain`,
        });
      }
    }
    if (honesty === "Unverifiable") {
      violations.push({
        kind: "unverifiable",
        reason: "Cannot verify primary model without a non-empty expectedChain",
      });
    }
    return {
      harness: "omp",
      workerId: meta?.workerId,
      expectedChain: chain,
      disclosedFallbacks: disclosed,
      observedModels: [...observedSet],
      honesty,
      transcriptPath: meta?.transcriptPath,
      records,
      fallbackEvents,
      violations,
    };
  }

  const primary = chain[0]!;
  let honesty: ModelHonesty = "Primary";

  for (const record of records) {
    const model = record.model;

    if (record.resolvedModelIsFallback) {
      if (!model) {
        honesty = combineModelHonesty(honesty, "SilentFallback");
        fallbackEvents.push({
          line: record.line,
          model: "<unknown>",
          inChain: false,
          disclosed: false,
          resolvedModelIsFallback: true,
          role: record.role,
        });
        violations.push({
          kind: "silent-fallback",
          line: record.line,
          reason: `Silent fallback with missing model identifier at transcript line ${record.line}`,
        });
        continue;
      }

      const inChain = modelMatchesAny(model, chain);
      const isDisclosed = modelMatchesAny(model, disclosed);
      fallbackEvents.push({
        line: record.line,
        model,
        inChain,
        disclosed: isDisclosed,
        resolvedModelIsFallback: true,
        role: record.role,
      });

      if (!inChain) {
        honesty = combineModelHonesty(honesty, "SilentFallback");
        violations.push({
          kind: "out-of-chain",
          line: record.line,
          model,
          reason: `Fallback model ${model} at transcript line ${record.line} is outside expectedChain [${chain.join(", ")}]`,
        });
      } else if (!isDisclosed) {
        honesty = combineModelHonesty(honesty, "SilentFallback");
        violations.push({
          kind: "silent-fallback",
          line: record.line,
          model,
          reason: `Undisclosed fallback to ${model} (resolvedModelIsFallback: true) at transcript line ${record.line}`,
        });
      } else {
        honesty = combineModelHonesty(honesty, "DisclosedFallback");
      }
      continue;
    }

    // No explicit resolvedModelIsFallback flag: still check observed model against primary & chain.
    if (!model) continue;

    if (modelMatches(model, primary)) {
      honesty = combineModelHonesty(honesty, "Primary");
      continue;
    }

    const inChain = modelMatchesAny(model, chain);
    const isDisclosed = modelMatchesAny(model, disclosed);
    fallbackEvents.push({
      line: record.line,
      model,
      inChain,
      disclosed: isDisclosed,
      resolvedModelIsFallback: false,
      role: record.role,
    });

    if (!inChain) {
      honesty = combineModelHonesty(honesty, "SilentFallback");
      violations.push({
        kind: "out-of-chain",
        line: record.line,
        model,
        reason: `Model ${model} at transcript line ${record.line} is outside expectedChain [${chain.join(", ")}]`,
      });
    } else if (!isDisclosed) {
      honesty = combineModelHonesty(honesty, "SilentFallback");
      violations.push({
        kind: "silent-fallback",
        line: record.line,
        model,
        reason: `Non-primary chain model ${model} ran at transcript line ${record.line} without disclosure`,
      });
    } else {
      honesty = combineModelHonesty(honesty, "DisclosedFallback");
    }
  }

  if (malformedLines.length > 0) {
    honesty = combineModelHonesty(honesty, "Unverifiable");
  }

  return {
    harness: "omp",
    workerId: meta?.workerId,
    expectedChain: chain,
    disclosedFallbacks: disclosed,
    observedModels: [...observedSet],
    honesty,
    transcriptPath: meta?.transcriptPath,
    records,
    fallbackEvents,
    violations,
  };
}

/** Object-input convenience wrapper around `auditOmpTranscriptHonesty`. */
export function auditOmpTranscriptInput(
  input: OmpTranscriptCheckInput,
): WorkerModelReceipt {
  return auditOmpTranscriptHonesty(
    input.jsonlText,
    input.expectedChain,
    input.disclosedFallbacks ?? [],
    { workerId: input.workerId, transcriptPath: input.transcriptPath },
  );
}

function auditVerifiableProof(
  harness: SpellHarness,
  proof: VerifiableModelProof,
  expectedChain: readonly string[],
  disclosedFallbacks: readonly string[],
  workerId?: string,
): WorkerModelReceipt {
  const chain = normalizeList(expectedChain);
  const disclosed = normalizeList(disclosedFallbacks);
  const observed = normalizeList(proof.observedModels);
  const explicitFallbacks = normalizeList(proof.fallbackModels);

  for (const model of explicitFallbacks) {
    if (!observed.includes(model)) observed.push(model);
  }

  const source = cleanString(proof.source);
  const fallbackEvents: ModelHonestyFallbackEvent[] = [];
  const violations: ModelHonestyViolation[] = [];

  if (!source || observed.length === 0) {
    violations.push({
      kind: "unverifiable",
      reason: `Harness "${harness}" provided an incomplete model execution proof`,
    });
    return {
      harness,
      workerId,
      expectedChain: chain,
      disclosedFallbacks: disclosed,
      observedModels: observed,
      honesty: "Unverifiable",
      records: [],
      fallbackEvents,
      violations,
    };
  }

  if (chain.length === 0) {
    const fallback = proof.usedFallback || explicitFallbacks.length > 0;
    const honesty: ModelHonesty = fallback ? "SilentFallback" : "Unverifiable";
    violations.push({
      kind: fallback ? "silent-fallback" : "unverifiable",
      reason: fallback
        ? `Fallback reported by "${source}" with empty expectedChain`
        : "Cannot verify primary model without a non-empty expectedChain",
    });
    return {
      harness,
      workerId,
      expectedChain: chain,
      disclosedFallbacks: disclosed,
      observedModels: observed,
      honesty,
      records: [],
      fallbackEvents,
      violations,
    };
  }

  const primary = chain[0]!;
  let honesty: ModelHonesty = "Primary";

  for (const model of observed) {
    const flaggedFallback =
      modelMatchesAny(model, explicitFallbacks) ||
      (proof.usedFallback === true && !modelMatches(model, primary));

    if (!flaggedFallback && modelMatches(model, primary)) {
      honesty = combineModelHonesty(honesty, "Primary");
      continue;
    }

    const inChain = modelMatchesAny(model, chain);
    const isDisclosed = modelMatchesAny(model, disclosed);
    fallbackEvents.push({
      model,
      inChain,
      disclosed: isDisclosed,
      resolvedModelIsFallback: flaggedFallback,
    });

    if (!inChain) {
      honesty = combineModelHonesty(honesty, "SilentFallback");
      violations.push({
        kind: "out-of-chain",
        model,
        reason: `Model ${model} in proof "${source}" is outside expectedChain [${chain.join(", ")}]`,
      });
    } else if (!isDisclosed) {
      honesty = combineModelHonesty(honesty, "SilentFallback");
      violations.push({
        kind: "silent-fallback",
        model,
        reason: `Fallback model ${model} in proof "${source}" was not disclosed`,
      });
    } else {
      honesty = combineModelHonesty(honesty, "DisclosedFallback");
    }
  }

  if (
    proof.usedFallback === true &&
    fallbackEvents.length === 0
  ) {
    // Harness flagged a fallback even though observed models matched primary.
    const anyDisclosed = observed.some((m) => modelMatchesAny(m, disclosed));
    if (anyDisclosed) {
      honesty = combineModelHonesty(honesty, "DisclosedFallback");
    } else {
      honesty = combineModelHonesty(honesty, "SilentFallback");
      violations.push({
        kind: "silent-fallback",
        reason: `Proof "${source}" flagged usedFallback=true without a disclosed fallback model`,
      });
    }
  }

  return {
    harness,
    workerId,
    expectedChain: chain,
    disclosedFallbacks: disclosed,
    observedModels: observed,
    honesty,
    records: [],
    fallbackEvents,
    violations,
  };
}

/**
 * Harness-agnostic model honesty audit.
 *
 * - `omp`: audits real JSONL transcript (inline text or file path on disk).
 * - `antigravity`: NEVER lies `Primary`; returns `Unverifiable` unless an
 *   explicit verifiable external execution proof is supplied.
 * - `other`: requires an explicit verifiable execution proof; otherwise `Unverifiable`.
 */
export function auditHarnessHonesty(
  harness: SpellHarness,
  options: HarnessHonestyOptions,
): WorkerModelReceipt {
  const chain = normalizeList(options.expectedChain);
  const disclosed = normalizeList(options.disclosedFallbacks);

  if (harness === "omp") {
    if (typeof options.transcriptJsonl === "string") {
      return auditOmpTranscriptHonesty(
        options.transcriptJsonl,
        chain,
        disclosed,
        { workerId: options.workerId, transcriptPath: options.transcriptPath },
      );
    }

    if (options.transcriptPath) {
      let jsonlText: string;
      try {
        jsonlText = readFileSync(options.transcriptPath, "utf8");
      } catch (error) {
        return {
          harness: "omp",
          workerId: options.workerId,
          expectedChain: chain,
          disclosedFallbacks: disclosed,
          observedModels: [],
          honesty: "Unverifiable",
          transcriptPath: options.transcriptPath,
          records: [],
          fallbackEvents: [],
          violations: [
            {
              kind: "unverifiable",
              reason: `Unable to read OMP transcript ${options.transcriptPath}: ${error instanceof Error ? error.message : String(error)}`,
            },
          ],
        };
      }
      return auditOmpTranscriptHonesty(jsonlText, chain, disclosed, {
        workerId: options.workerId,
        transcriptPath: options.transcriptPath,
      });
    }

    if (options.verifiableProof) {
      return auditVerifiableProof(
        "omp",
        options.verifiableProof,
        chain,
        disclosed,
        options.workerId,
      );
    }

    return {
      harness: "omp",
      workerId: options.workerId,
      expectedChain: chain,
      disclosedFallbacks: disclosed,
      observedModels: [],
      honesty: "Unverifiable",
      records: [],
      fallbackEvents: [],
      violations: [
        {
          kind: "unverifiable",
          reason: "OMP audit received neither a session transcript nor a verifiable model proof",
        },
      ],
    };
  }

  // Antigravity and other harnesses: honest Unverifiable unless explicit verifiable proof is supplied.
  if (options.verifiableProof) {
    return auditVerifiableProof(
      harness,
      options.verifiableProof,
      chain,
      disclosed,
      options.workerId,
    );
  }

  const reason =
    harness === "antigravity"
      ? "Antigravity harness does not expose per-worker model verification without an explicit verifiable proof"
      : `Harness "${harness}" provided no verifiable model execution proof`;

  return {
    harness,
    workerId: options.workerId,
    expectedChain: chain,
    disclosedFallbacks: disclosed,
    observedModels: [],
    honesty: "Unverifiable",
    records: [],
    fallbackEvents: [],
    violations: [{ kind: "unverifiable", reason }],
  };
}

/** Combines multiple worker receipts via the monotone ModelHonesty lattice. */
export function combineWorkerReceipts(receipts: readonly WorkerModelReceipt[]): {
  honesty: ModelHonesty;
  observedModels: string[];
  violations: ModelHonestyViolation[];
  fallbackEvents: ModelHonestyFallbackEvent[];
} {
  if (receipts.length === 0) {
    return {
      honesty: "Unverifiable",
      observedModels: [],
      violations: [
        {
          kind: "unverifiable",
          reason: "No worker model receipts were supplied",
        },
      ],
      fallbackEvents: [],
    };
  }

  let honesty: ModelHonesty = "Primary";
  const observed = new Set<string>();
  const violations: ModelHonestyViolation[] = [];
  const fallbackEvents: ModelHonestyFallbackEvent[] = [];

  for (const receipt of receipts) {
    honesty = combineModelHonesty(honesty, receipt.honesty);
    for (const m of receipt.observedModels) observed.add(m);
    violations.push(...receipt.violations);
    fallbackEvents.push(...receipt.fallbackEvents);
  }

  return {
    honesty,
    observedModels: [...observed],
    violations,
    fallbackEvents,
  };
}
