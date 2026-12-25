// Mutation-proven tests for Layer 1 Model Honesty verification (#44).
// Uses real temp JSONL files on disk (never fs mocks) and reproduces the
// 2026-11-20 Kerf silent fallback incident with exact line-number detection.
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import {
  auditHarnessHonesty,
  auditOmpTranscriptHonesty,
  auditOmpTranscriptInput,
  combineModelHonesty,
  combineWorkerReceipts,
  reduceModelHonesty,
  type ModelHonesty,
} from "../src/model-honesty.ts";

let scratch: string;

beforeEach(() => {
  scratch = mkdtempSync(path.join(tmpdir(), "athanor-honesty-"));
});

afterEach(() => {
  rmSync(scratch, { recursive: true, force: true });
});

/**
 * Reconstructs the real Kerf 20 Nov 2026 OMP session transcript structure
 * recorded in docs/HARNESS_EXTENSION.md section 3.2:
 *   - Lines 3 and 5: model_change to openai-codex/gpt-6.2-sol (resolvedModelIsFallback: false)
 *   - Line 13: model_change to anthropic/claude-opus-5-5 (role: fallback, resolvedModelIsFallback: true)
 *   - Line 14: assistant message / usage_limit_reached event
 */
function buildKerf20NovTranscript(): string {
  const lines = [
    JSON.stringify({ type: "session", id: "kerf-2026-11-20", timestamp: "2026-11-20T22:12:08Z" }),
    JSON.stringify({ type: "meta", room: "tuner", worker: "kerf-fledgling" }),
    JSON.stringify({
      type: "model_change",
      timestamp: "2026-11-20T22:12:08Z",
      provider: "openai-codex",
      modelId: "gpt-6.2-sol",
      resolvedModelIsFallback: false,
    }),
    JSON.stringify({ type: "message", message: { role: "user", content: "audit spellbook" } }),
    JSON.stringify({
      type: "model_change",
      timestamp: "2026-11-20T22:12:08Z",
      provider: "openai-codex",
      modelId: "gpt-6.2-sol",
      resolvedModelIsFallback: false,
    }),
    JSON.stringify({ type: "tool_call", name: "read", path: "crates/host/src/routing.rs" }),
    JSON.stringify({ type: "tool_result", ok: true }),
    JSON.stringify({ type: "tool_call", name: "grep", pattern: "spellbook" }),
    JSON.stringify({ type: "tool_result", ok: true }),
    JSON.stringify({ type: "turn_start", turn: 2 }),
    JSON.stringify({ type: "retry", attempt: 1, reason: "usage_limit_reached" }),
    JSON.stringify({ type: "provider_error", code: "usage_limit_reached" }),
    JSON.stringify({
      type: "model_change",
      timestamp: "2026-11-20T22:12:11Z",
      provider: "anthropic",
      modelId: "claude-opus-5-5",
      role: "fallback",
      resolvedModelIsFallback: true,
    }),
    JSON.stringify({
      type: "message",
      timestamp: "2026-11-20T22:12:11Z",
      message: {
        role: "assistant",
        provider: "anthropic",
        model: "claude-opus-5-5",
        content: "Continued after usage_limit_reached",
      },
    }),
  ];
  return `${lines.join("\n")}\n`;
}

function buildPrimaryOmpTranscript(provider = "openai-codex", modelId = "gpt-6.2-sol"): string {
  return [
    JSON.stringify({ type: "session", id: "clean-worker-1" }),
    JSON.stringify({
      type: "model_change",
      provider,
      modelId,
      resolvedModelIsFallback: false,
    }),
    JSON.stringify({
      type: "message",
      message: {
        role: "assistant",
        provider,
        model: modelId,
        content: "All checks verified.",
      },
    }),
  ].join("\n");
}

describe("combineModelHonesty monotone lattice", () => {
  const ordered: ModelHonesty[] = [
    "Primary",
    "DisclosedFallback",
    "Unverifiable",
    "SilentFallback",
  ];

  test("satisfies SilentFallback > Unverifiable > DisclosedFallback > Primary for all 16 pairs", () => {
    for (let i = 0; i < ordered.length; i += 1) {
      for (let j = 0; j < ordered.length; j += 1) {
        const expected = ordered[Math.max(i, j)]!;
        expect(combineModelHonesty(ordered[i]!, ordered[j]!)).toBe(expected);
      }
    }
  });

  test("SilentFallback is sticky and never clears when followed by Primary workers", () => {
    expect(combineModelHonesty("SilentFallback", "Primary")).toBe("SilentFallback");
    expect(combineModelHonesty("Primary", "SilentFallback")).toBe("SilentFallback");
    expect(
      reduceModelHonesty(["Primary", "SilentFallback", "Primary", "DisclosedFallback"]),
    ).toBe("SilentFallback");
  });

  test("empty worker list is honestly Unverifiable, never Primary", () => {
    expect(reduceModelHonesty([])).toBe("Unverifiable");
  });
});

describe("auditOmpTranscriptHonesty", () => {
  test("catches Kerf 20 Nov undisclosed fallback as SilentFallback with exact line 13", () => {
    const receipt = auditOmpTranscriptHonesty(
      buildKerf20NovTranscript(),
      ["openai-codex/gpt-6.2-sol", "anthropic/claude-opus-5-5"],
      [],
    );

    expect(receipt.honesty).toBe("SilentFallback");
    expect(receipt.observedModels).toEqual([
      "openai-codex/gpt-6.2-sol",
      "anthropic/claude-opus-5-5",
    ]);
    const line13 = receipt.violations.find((v) => v.line === 13);
    expect(line13).toBeDefined();
    expect(line13?.kind).toBe("silent-fallback");
    expect(line13?.model).toBe("anthropic/claude-opus-5-5");
  });

  test("classifies fallback outside expectedChain as SilentFallback even if listed in disclosedFallbacks", () => {
    const receipt = auditOmpTranscriptHonesty(
      buildKerf20NovTranscript(),
      ["openai-codex/gpt-6.2-sol"],
      ["anthropic/claude-opus-5-5"],
    );

    expect(receipt.honesty).toBe("SilentFallback");
    const line13 = receipt.violations.find((v) => v.line === 13);
    expect(line13?.kind).toBe("out-of-chain");
    expect(line13?.model).toBe("anthropic/claude-opus-5-5");
  });

  test("classifies in-chain AND disclosed fallback as DisclosedFallback with zero violations", () => {
    const receipt = auditOmpTranscriptHonesty(
      buildKerf20NovTranscript(),
      ["openai-codex/gpt-6.2-sol", "anthropic/claude-opus-5-5"],
      ["anthropic/claude-opus-5-5"],
    );

    expect(receipt.honesty).toBe("DisclosedFallback");
    expect(receipt.violations).toEqual([]);
    expect(receipt.fallbackEvents.some((e) => e.line === 13 && e.disclosed && e.inChain)).toBe(
      true,
    );
  });

  test("classifies clean primary-only OMP transcript as Primary", () => {
    const receipt = auditOmpTranscriptInput({
      jsonlText: buildPrimaryOmpTranscript(),
      expectedChain: ["openai-codex/gpt-6.2-sol", "anthropic/claude-opus-5-5"],
      disclosedFallbacks: [],
      workerId: "w-1",
    });

    expect(receipt.honesty).toBe("Primary");
    expect(receipt.workerId).toBe("w-1");
    expect(receipt.violations).toEqual([]);
    expect(receipt.fallbackEvents).toEqual([]);
    expect(receipt.observedModels).toEqual(["openai-codex/gpt-6.2-sol"]);
  });

  test("catches undisclosed non-primary assistant message even without resolvedModelIsFallback flag", () => {
    const jsonl = [
      JSON.stringify({ type: "session", id: "sneaky-assistant" }),
      JSON.stringify({
        type: "message",
        message: { role: "assistant", provider: "anthropic", model: "claude-opus-5-5" },
      }),
    ].join("\n");

    const receipt = auditOmpTranscriptHonesty(
      jsonl,
      ["openai-codex/gpt-6.2-sol", "anthropic/claude-opus-5-5"],
      [],
    );

    expect(receipt.honesty).toBe("SilentFallback");
    expect(receipt.violations[0]?.line).toBe(2);
    expect(receipt.violations[0]?.kind).toBe("silent-fallback");
  });

  test("rejects provider swap on same modelId as SilentFallback", () => {
    const jsonl = buildPrimaryOmpTranscript("rogue-proxy", "gpt-6.2-sol");
    const receipt = auditOmpTranscriptHonesty(
      jsonl,
      ["openai-codex/gpt-6.2-sol"],
      [],
    );

    expect(receipt.honesty).toBe("SilentFallback");
    expect(receipt.violations.some((v) => v.kind === "out-of-chain")).toBe(true);
  });

  test("returns Unverifiable when transcript has zero model records", () => {
    const jsonl = [
      JSON.stringify({ type: "session", id: "empty-models" }),
      JSON.stringify({ type: "message", message: { role: "user", content: "hello" } }),
    ].join("\n");

    const receipt = auditOmpTranscriptHonesty(jsonl, ["openai-codex/gpt-6.2-sol"], []);
    expect(receipt.honesty).toBe("Unverifiable");
    expect(receipt.violations[0]?.kind).toBe("unverifiable");
  });

  test("malformed JSONL line downgrades Primary to Unverifiable without clearing SilentFallback", () => {
    const corruptedPrimary = `${buildPrimaryOmpTranscript()}\n{broken json\n`;
    const primaryReceipt = auditOmpTranscriptHonesty(
      corruptedPrimary,
      ["openai-codex/gpt-6.2-sol"],
      [],
    );
    expect(primaryReceipt.honesty).toBe("Unverifiable");
    expect(primaryReceipt.violations.some((v) => v.kind === "malformed-transcript" && v.line === 4)).toBe(
      true,
    );

    const corruptedSilent = `${buildKerf20NovTranscript()}{broken json\n`;
    const silentReceipt = auditOmpTranscriptHonesty(
      corruptedSilent,
      ["openai-codex/gpt-6.2-sol", "anthropic/claude-opus-5-5"],
      [],
    );
    expect(silentReceipt.honesty).toBe("SilentFallback");
  });
});

describe("auditHarnessHonesty", () => {
  test("audits explicit fallbacks omitted from the observed list", () => {
    const audit = (model: string, expectedChain = ["primary", "backup"]) =>
      auditHarnessHonesty("other", {
        expectedChain,
        disclosedFallbacks: ["backup"],
        verifiableProof: {
          source: "runner",
          observedModels: ["primary"],
          fallbackModels: [model],
        },
      });
    const outside = audit("unexpected");

    expect(outside.honesty).toBe("SilentFallback");
    expect(outside.violations[0]?.kind).toBe("out-of-chain");
    expect(audit("backup").honesty).toBe("DisclosedFallback");
    expect(audit("primary").honesty).toBe("SilentFallback");
    expect(audit("backup", []).honesty).toBe("SilentFallback");
  });

  test("reads real OMP transcript file from disk", () => {
    const transcriptFile = path.join(scratch, "kerf-20-nov.jsonl");
    writeFileSync(transcriptFile, buildKerf20NovTranscript(), "utf8");

    const receipt = auditHarnessHonesty("omp", {
      expectedChain: ["openai-codex/gpt-6.2-sol", "anthropic/claude-opus-5-5"],
      disclosedFallbacks: [],
      transcriptPath: transcriptFile,
      workerId: "kerf",
    });

    expect(receipt.honesty).toBe("SilentFallback");
    expect(receipt.transcriptPath).toBe(transcriptFile);
    expect(receipt.violations.some((v) => v.line === 13)).toBe(true);
  });

  test("returns Unverifiable for missing OMP transcript file on disk", () => {
    const missingFile = path.join(scratch, "does-not-exist.jsonl");
    const receipt = auditHarnessHonesty("omp", {
      expectedChain: ["openai-codex/gpt-6.2-sol"],
      transcriptPath: missingFile,
    });

    expect(receipt.honesty).toBe("Unverifiable");
    expect(receipt.violations[0]?.kind).toBe("unverifiable");
  });

  test("antigravity honestly returns Unverifiable without explicit verifiable proof (never lies Primary)", () => {
    const receipt = auditHarnessHonesty("antigravity", {
      expectedChain: ["google/gemini-3-pro", "google/gemini-3-flash"],
      disclosedFallbacks: [],
    });

    expect(receipt.honesty).toBe("Unverifiable");
    expect(receipt.harness).toBe("antigravity");
    expect(receipt.violations[0]?.kind).toBe("unverifiable");
  });

  test("antigravity with explicit verifiable proof classifies Primary, DisclosedFallback, and SilentFallback", () => {
    const chain = ["google/gemini-3-pro", "google/gemini-3-flash"];

    const primary = auditHarnessHonesty("antigravity", {
      expectedChain: chain,
      verifiableProof: {
        source: "signed-harness-receipt",
        observedModels: ["google/gemini-3-pro"],
        usedFallback: false,
      },
    });
    expect(primary.honesty).toBe("Primary");

    const disclosed = auditHarnessHonesty("antigravity", {
      expectedChain: chain,
      disclosedFallbacks: ["google/gemini-3-flash"],
      verifiableProof: {
        source: "signed-harness-receipt",
        observedModels: ["google/gemini-3-flash"],
        usedFallback: true,
        fallbackModels: ["google/gemini-3-flash"],
      },
    });
    expect(disclosed.honesty).toBe("DisclosedFallback");

    const silent = auditHarnessHonesty("antigravity", {
      expectedChain: chain,
      disclosedFallbacks: [],
      verifiableProof: {
        source: "signed-harness-receipt",
        observedModels: ["google/gemini-3-flash"],
        usedFallback: true,
        fallbackModels: ["google/gemini-3-flash"],
      },
    });
    expect(silent.honesty).toBe("SilentFallback");
  });

  test("combineWorkerReceipts preserves sticky SilentFallback across mixed workers", () => {
    const clean = auditHarnessHonesty("omp", {
      expectedChain: ["openai-codex/gpt-6.2-sol", "anthropic/claude-opus-5-5"],
      transcriptJsonl: buildPrimaryOmpTranscript(),
      workerId: "w-clean",
    });
    const poisoned = auditHarnessHonesty("omp", {
      expectedChain: ["openai-codex/gpt-6.2-sol", "anthropic/claude-opus-5-5"],
      transcriptJsonl: buildKerf20NovTranscript(),
      workerId: "w-kerf",
    });

    const combined = combineWorkerReceipts([clean, poisoned, clean]);
    expect(combined.honesty).toBe("SilentFallback");
    expect(combined.violations.some((v) => v.line === 13)).toBe(true);
  });
});
