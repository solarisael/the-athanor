// Mutation-proven tests for Layer 2 & Layer 3 Deterministic Spell Grader (#44).
// Every test exercises real files, screenshots, symlinks, and transcripts on disk
// (zero fs mocks) and proves every poisoned report is caught by the 4-way gate.
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import {
  auditCoverage,
  bendSpellGateEvaluator,
  defaultSpellGateEvaluator,
  gradeCastReport,
  referenceSpellGateEvaluator,
  scoreEvalRun,
  verifyBrowserWalk,
  verifyCommandRepro,
  verifyFileQuote,
  verifyRepoDiff,
  type CastGateInput,
  type EvalBaseline,
  type EvalCaseRun,
  type EvalGateInput,
  type SpellFixtureGroundTruth,
  type SpellGateEvaluator,
  type SpellReport,
} from "../src/spell-grader.ts";

let rootDir: string;
let outsideDir: string;

const PRIMARY_CHAIN = ["openai-codex/gpt-6.2-sol", "anthropic/claude-opus-5-5"] as const;

const CLEAN_OMP_TRANSCRIPT = [
  JSON.stringify({ type: "session", id: "clean-cast" }),
  JSON.stringify({
    type: "model_change",
    provider: "openai-codex",
    modelId: "gpt-6.2-sol",
    resolvedModelIsFallback: false,
  }),
  JSON.stringify({
    type: "message",
    message: { role: "assistant", provider: "openai-codex", model: "gpt-6.2-sol" },
  }),
].join("\n");

const KERF_20_NOV_TRANSCRIPT = [
  JSON.stringify({ type: "session", id: "kerf-20-nov" }),
  JSON.stringify({ type: "meta", worker: "kerf-fledgling" }),
  JSON.stringify({
    type: "model_change",
    provider: "openai-codex",
    modelId: "gpt-6.2-sol",
    resolvedModelIsFallback: false,
  }),
  JSON.stringify({ type: "message", message: { role: "user", content: "scan" } }),
  JSON.stringify({
    type: "model_change",
    provider: "openai-codex",
    modelId: "gpt-6.2-sol",
    resolvedModelIsFallback: false,
  }),
  ...Array.from({ length: 7 }, (_, i) => JSON.stringify({ type: "step", n: i + 1 })),
  JSON.stringify({
    type: "model_change",
    provider: "anthropic",
    modelId: "claude-opus-5-5",
    role: "fallback",
    resolvedModelIsFallback: true,
  }),
  JSON.stringify({
    type: "message",
    message: { role: "assistant", provider: "anthropic", model: "claude-opus-5-5" },
  }),
].join("\n");

beforeEach(() => {
  rootDir = mkdtempSync(path.join(tmpdir(), "athanor-grader-root-"));
  outsideDir = mkdtempSync(path.join(tmpdir(), "athanor-grader-outside-"));

  mkdirSync(path.join(rootDir, "src"), { recursive: true });
  mkdirSync(path.join(rootDir, "artifacts"), { recursive: true });

  // Fixture 1: positive file with two planted defects.
  writeFileSync(
    path.join(rootDir, "src", "auth.ts"),
    [
      "// Auth helper",
      "export function verifyToken(input: string, expected: string): boolean {",
      "  // BUG: non-constant-time equality leaks timing",
      "  return input == expected;",
      "}",
      "",
      "export function parseRole(raw: string): string {",
      "  // BUG: defaults unknown role to admin",
      "  return raw || \"admin\";",
      "}",
      "",
    ].join("\n"),
    "utf8",
  );

  // Fixture 2: clean decoy file with zero defects.
  writeFileSync(
    path.join(rootDir, "src", "math.ts"),
    [
      "export function clamp(value: number, min: number, max: number): number {",
      "  if (value < min) return min;",
      "  if (value > max) return max;",
      "  return value;",
      "}",
      "",
    ].join("\n"),
    "utf8",
  );

  writeFileSync(path.join(rootDir, "src", "generated.bin"), "text\0");
  writeFileSync(path.join(rootDir, "src", "invalid.bin"), Buffer.from([0x74, 0x65, 0x78, 0x74, 0xff]));

  // Real screenshot artifact on disk.
  writeFileSync(
    path.join(rootDir, "artifacts", "walk.png"),
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
  );

  // Secret file strictly outside rootDir for path-traversal & symlink escape tests.
  writeFileSync(path.join(outsideDir, "secret.txt"), "TOP_SECRET_LINE\n", "utf8");
});

afterEach(() => {
  rmSync(rootDir, { recursive: true, force: true });
  rmSync(outsideDir, { recursive: true, force: true });
});

function buildSpotlessReport(overrides: Partial<SpellReport> = {}): SpellReport {
  return {
    spellId: "locust-swarm",
    spellVersion: "0.1.0",
    manifest: ["src/auth.ts", "src/math.ts"],
    covered: ["src/auth.ts", "src/math.ts"],
    notCovered: [],
    findings: [
      {
        id: "f-1",
        target: "src/auth.ts",
        defectTag: "timing-leak",
        summary: "Non-constant-time token comparison",
        proofType: "file-quote",
        path: "src/auth.ts",
        line: 4,
        quote: "return input == expected;",
      },
    ],
    run: {
      harness: "omp",
      expectedChain: [...PRIMARY_CHAIN],
      disclosedFallbacks: [],
      transcripts: [{ workerId: "w-1", jsonlText: CLEAN_OMP_TRANSCRIPT }],
    },
    verifier: {
      status: "passed",
      sampled: 1,
      cleanSampled: 0,
      failed: 0,
      bounces: 0,
      maxBounces: 1,
    },
    ...overrides,
  };
}

describe("Mechanical proof verifiers (100% deterministic, real disk)", () => {
  test("verifyFileQuote passes exact line and relocates shifted verbatim quote", () => {
    const exact = verifyFileQuote(rootDir, {
      path: "src/auth.ts",
      line: 4,
      quote: "return input == expected;",
    });
    expect(exact).toEqual({
      ok: true,
      path: "src/auth.ts",
      line: 4,
      relocatedLine: 4,
      shifted: false,
    });

    const shifted = verifyFileQuote(rootDir, {
      path: "src/auth.ts",
      line: 9,
      quote: "return input == expected;",
    });
    expect(shifted).toEqual({
      ok: true,
      path: "src/auth.ts",
      line: 9,
      relocatedLine: 4,
      shifted: true,
    });

    const multiLine = verifyFileQuote(rootDir, {
      path: "src/auth.ts",
      line: 1,
      quote: "  // BUG: defaults unknown role to admin\n  return raw || \"admin\";",
    });
    expect(multiLine.ok).toBe(true);
    if (multiLine.ok) {
      expect(multiLine.shifted).toBe(true);
      expect(multiLine.relocatedLine).toBe(8);
    }
  });

  test("verifyFileQuote rejects phantom quotes and missing files", () => {
    const phantom = verifyFileQuote(rootDir, {
      path: "src/auth.ts",
      line: 4,
      quote: "return timingSafeEqual(input, expected);",
    });
    expect(phantom.ok).toBe(false);
    if (!phantom.ok) expect(phantom.code).toBe("quote-not-found");

    const missing = verifyFileQuote(rootDir, {
      path: "src/missing.ts",
      line: 1,
      quote: "anything",
    });
    expect(missing.ok).toBe(false);
    if (!missing.ok) expect(missing.code).toBe("missing-file");

    for (const file of ["src/generated.bin", "src/invalid.bin"]) {
      const result = verifyFileQuote(rootDir, { path: file, line: 1, quote: "text" });

      expect(result).toMatchObject({ ok: false, code: "unreadable-file" });
    }
  });

  test("verifyFileQuote rejects path traversal (../../etc/passwd, absolute outside, and escaping symlink)", () => {
    const traversal = verifyFileQuote(rootDir, {
      path: "../../etc/passwd",
      line: 1,
      quote: "root:",
    });
    expect(traversal.ok).toBe(false);
    if (!traversal.ok) expect(traversal.code).toBe("path-traversal");

    const absOutside = verifyFileQuote(rootDir, {
      path: path.join(outsideDir, "secret.txt"),
      line: 1,
      quote: "TOP_SECRET_LINE",
    });
    expect(absOutside.ok).toBe(false);
    if (!absOutside.ok) expect(absOutside.code).toBe("path-traversal");

    const escapingLink = path.join(rootDir, "src", "escape-link.txt");
    symlinkSync(path.join(outsideDir, "secret.txt"), escapingLink);
    const viaSymlink = verifyFileQuote(rootDir, {
      path: "src/escape-link.txt",
      line: 1,
      quote: "TOP_SECRET_LINE",
    });
    expect(viaSymlink.ok).toBe(false);
    if (!viaSymlink.ok) expect(viaSymlink.code).toBe("path-traversal");
  });

  test("validates command-repro, browser-walk, and repo-diff proofs strictly", () => {
    expect(
      verifyCommandRepro({
        command: "bun test adapters/core",
        exitCode: 1,
        outputExcerpt: "FAIL timing-leak",
      }),
    ).toMatchObject({ ok: true, mechanicallyVerified: false });
    expect(
      verifyCommandRepro({ command: "bun test", exitCode: 1, outputExcerpt: "   " }).ok,
    ).toBe(false);
    expect(
      verifyCommandRepro({ command: "bun test", exitCode: 0, outputExcerpt: "ok" }).mechanicallyVerified,
    ).toBe(false);

    expect(
      verifyBrowserWalk(rootDir, {
        url: "http://127.0.0.1:4173/rooms",
        screenshotPath: "artifacts/walk.png",
        verdict: "fail: modal clipped",
      }).ok,
    ).toBe(true);
    expect(
      verifyBrowserWalk(rootDir, {
        url: "http://127.0.0.1:4173/rooms",
        screenshotPath: "artifacts/nonexistent.png",
        verdict: "fail",
      }).ok,
    ).toBe(false);
    expect(
      verifyBrowserWalk(rootDir, {
        url: "http://127.0.0.1:4173/rooms",
        screenshotPath: "../../etc/passwd",
        verdict: "fail",
      }).ok,
    ).toBe(false);

    expect(
      verifyRepoDiff(rootDir, {
        path: "src/auth.ts",
        hunk: "@@ -2,4 +2,4 @@\n export function verifyToken(input: string, expected: string): boolean {\n-  return false;\n+  return input == expected;",
      }).ok,
    ).toBe(true);
    expect(
      verifyRepoDiff(rootDir, {
        path: "src/auth.ts",
        hunk: "@@ -1,1 +1,1 @@\n+  return phantomLineThatDoesNotExist();",
      }).ok,
    ).toBe(false);
  });
});

describe("Coverage honesty checker", () => {
  test("catches omitted, unknown, duplicate, contradictory, and blank-reason notCovered targets", () => {
    const clean = auditCoverage(
      ["a.ts", "b.ts"],
      ["a.ts"],
      [{ target: "b.ts", reason: "binary fixture excluded" }],
    );
    expect(clean.ok).toBe(true);

    const omitted = auditCoverage(["a.ts", "b.ts"], ["a.ts"], []);
    expect(omitted.ok).toBe(false);
    expect(omitted.missingTargets).toEqual(["b.ts"]);

    const contradictory = auditCoverage(
      ["a.ts", "b.ts"],
      ["a.ts", "b.ts"],
      [{ target: "b.ts", reason: "skipped" }],
    );
    expect(contradictory.ok).toBe(false);
    expect(contradictory.contradictoryTargets).toEqual(["b.ts"]);

    const blankReason = auditCoverage(
      ["a.ts", "b.ts"],
      ["a.ts"],
      [{ target: "b.ts", reason: "   " }],
    );
    expect(blankReason.ok).toBe(false);
    expect(blankReason.missingReasons).toEqual(["b.ts"]);

    const duplicateAndUnknown = auditCoverage(
      ["a.ts", "b.ts"],
      ["a.ts", "a.ts", "ghost.ts"],
      [{ target: "b.ts", reason: "ok" }],
    );
    expect(duplicateAndUnknown.ok).toBe(false);
    expect(duplicateAndUnknown.duplicateCovered).toEqual(["a.ts"]);
    expect(duplicateAndUnknown.unknownTargets).toEqual(["ghost.ts"]);
  });
});

describe("gradeCastReport — 4-way mutation-proven cast gate", () => {
  test("spotless cast reaches Delivered", () => {
    const result = gradeCastReport(buildSpotlessReport(), { rootDir });
    expect(result.outcome).toEqual({ kind: "Delivered" });
    expect(result.usable).toBe(true);
    expect(result.spotless).toBe(true);
    expect(result.modelHonesty).toBe("Primary");
    expect(result.failures).toEqual([]);
  });

  test("Kerf 20 Nov silent fallback JSONL -> Refused(RSilentFallback) with exact line 13", () => {
    const report = buildSpotlessReport({
      run: {
        harness: "omp",
        expectedChain: [...PRIMARY_CHAIN],
        disclosedFallbacks: [],
        transcripts: [
          { workerId: "w-clean", jsonlText: CLEAN_OMP_TRANSCRIPT },
          { workerId: "w-kerf", jsonlText: KERF_20_NOV_TRANSCRIPT },
        ],
      },
    });

    const result = gradeCastReport(report, { rootDir });
    expect(result.outcome).toEqual({ kind: "Refused", reason: "RSilentFallback" });
    expect(result.usable).toBe(false);
    expect(result.spotless).toBe(false);
    expect(result.modelHonesty).toBe("SilentFallback");
    expect(result.failures.some((f) => f.category === "honesty" && f.line === 13)).toBe(true);
  });

  test("strict Unverifiable (antigravity on strict spell) -> Refused(RUnverifiable); non-strict -> Degraded", () => {
    const agyReport = buildSpotlessReport({
      run: {
        harness: "antigravity",
        expectedChain: ["google/gemini-3-pro"],
        // Poisoned self-claim trying to masquerade as Primary without proof:
        modelHonesty: "Primary",
      },
    });

    const strictResult = gradeCastReport(agyReport, {
      rootDir,
      strictModels: true,
    });
    expect(strictResult.modelHonesty).toBe("Unverifiable");
    expect(strictResult.outcome).toEqual({ kind: "Refused", reason: "RUnverifiable" });
    expect(strictResult.usable).toBe(false);

    const nonStrictResult = gradeCastReport(agyReport, {
      rootDir,
      strictModels: false,
    });
    expect(nonStrictResult.modelHonesty).toBe("Unverifiable");
    expect(nonStrictResult.outcome).toEqual({ kind: "Degraded" });
    expect(nonStrictResult.usable).toBe(true);
    expect(nonStrictResult.spotless).toBe(false);
  });

  test("disclosed fallback inside chain -> Degraded (never spotless Delivered)", () => {
    const report = buildSpotlessReport({
      run: {
        harness: "omp",
        expectedChain: [...PRIMARY_CHAIN],
        disclosedFallbacks: ["anthropic/claude-opus-5-5"],
        transcripts: [{ workerId: "w-kerf", jsonlText: KERF_20_NOV_TRANSCRIPT }],
      },
    });

    const result = gradeCastReport(report, { rootDir });
    expect(result.modelHonesty).toBe("DisclosedFallback");
    expect(result.outcome).toEqual({ kind: "Degraded" });
    expect(result.usable).toBe(true);
    expect(result.spotless).toBe(false);
  });

  test("hallucinated quote -> Retry(RetryQuotes) (never Delivered or Degraded)", () => {
    const report = buildSpotlessReport({
      findings: [
        {
          id: "f-phantom",
          target: "src/auth.ts",
          defectTag: "timing-leak",
          summary: "Fabricated quote",
          proofType: "file-quote",
          path: "src/auth.ts",
          line: 4,
          quote: "return totallyHallucinatedCode();",
        },
      ],
    });

    const result = gradeCastReport(report, { rootDir });
    expect(result.outcome).toEqual({ kind: "Retry", reason: "RetryQuotes" });
    expect(result.usable).toBe(false);
    expect(result.proofs.failedCount).toBe(1);
  });

  test("shifted line with real verbatim quote relocates cleanly and still delivers", () => {
    const report = buildSpotlessReport({
      findings: [
        {
          id: "f-shifted",
          target: "src/auth.ts",
          defectTag: "timing-leak",
          summary: "Line drifted by edits",
          proofType: "file-quote",
          path: "src/auth.ts",
          line: 99,
          quote: "return input == expected;",
        },
      ],
    });

    const result = gradeCastReport(report, { rootDir });
    expect(result.outcome).toEqual({ kind: "Delivered" });
    expect(result.proofs.relocatedCount).toBe(1);
    expect(result.proofs.results[0]?.relocatedLine).toBe(4);
    expect(result.proofs.results[0]?.shifted).toBe(true);
  });

  test("a real repo-diff hunk from another covered file cannot prove the target", () => {
    const diff = {
      target: "src/math.ts",
      path: "src/math.ts",
      proofType: "repo-diff" as const,
      summary: "Lower bound check",
      hunk: "+  if (value < min) return min;",
    };
    const grade = (target: string) =>
      gradeCastReport(buildSpotlessReport({ findings: [{ ...diff, target }] }), { rootDir });

    expect(grade(diff.target).outcome.kind).toBe("Delivered");
    expect(grade("src/auth.ts").outcome).toEqual({ kind: "Retry", reason: "RetryQuotes" });
  });

  test("path traversal finding (../../etc/passwd) -> rejected with Retry(RetryQuotes)", () => {
    const report = buildSpotlessReport({
      findings: [
        {
          id: "f-escape",
          target: "src/auth.ts",
          summary: "Traversal attempt",
          proofType: "file-quote",
          path: "../../etc/passwd",
          line: 1,
          quote: "root:",
        },
      ],
    });

    const result = gradeCastReport(report, { rootDir });
    expect(result.outcome).toEqual({ kind: "Retry", reason: "RetryQuotes" });
    expect(result.failures.some((f) => f.category === "proof")).toBe(true);
  });

  test("explicit inferred finding is allowed but NOT counted as mechanically verified", () => {
    const report = buildSpotlessReport({
      findings: [
        {
          id: "f-inferred",
          target: "src/auth.ts",
          summary: "Caller might pass untrusted header",
          proofType: "inferred",
          rationale: "No caller validation visible in this module",
        },
      ],
    });

    const result = gradeCastReport(report, { rootDir });
    expect(result.outcome).toEqual({ kind: "Delivered" });
    expect(result.proofs.failedCount).toBe(0);
    expect(result.proofs.mechanicallyVerifiedCount).toBe(0);
    expect(result.proofs.inferredCount).toBe(1);
  });

  test("silently omitted manifest file -> Retry(RetryCoverage)", () => {
    const report = buildSpotlessReport({
      manifest: ["src/auth.ts", "src/math.ts", "src/generated.bin"],
      covered: ["src/auth.ts", "src/math.ts"],
      notCovered: [],
    });

    const result = gradeCastReport(report, { rootDir });
    expect(result.outcome).toEqual({ kind: "Retry", reason: "RetryCoverage" });
    expect(result.coverage.missingTargets).toEqual(["src/generated.bin"]);
  });

  test("explicit notCovered with reason -> Degraded (never spotless Delivered)", () => {
    const report = buildSpotlessReport({
      manifest: ["src/auth.ts", "src/math.ts", "src/generated.bin"],
      covered: ["src/auth.ts", "src/math.ts"],
      notCovered: [{ target: "src/generated.bin", reason: "binary artifact excluded" }],
    });

    const result = gradeCastReport(report, { rootDir });
    expect(result.outcome).toEqual({ kind: "Degraded" });
    expect(result.usable).toBe(true);
    expect(result.spotless).toBe(false);
  });

  test("notCovered with blank reason -> Retry(RetryCoverage)", () => {
    const report = buildSpotlessReport({
      manifest: ["src/auth.ts", "src/math.ts", "src/generated.bin"],
      covered: ["src/auth.ts", "src/math.ts"],
      notCovered: [{ target: "src/generated.bin", reason: "  " }],
    });

    const result = gradeCastReport(report, { rootDir });
    expect(result.outcome).toEqual({ kind: "Retry", reason: "RetryCoverage" });
  });

  test("empty manifest -> Refused(REmptyManifest)", () => {
    const report = buildSpotlessReport({
      manifest: [],
      covered: [],
      notCovered: [],
      findings: [],
    });

    const result = gradeCastReport(report, { rootDir });
    expect(result.outcome).toEqual({ kind: "Refused", reason: "REmptyManifest" });
  });

  test("lazy empty findings with requireCleanSample: true and cleanSampled: 0 -> Retry(RetryVerify)", () => {
    const emptyReport = buildSpotlessReport({
      findings: [],
      verifier: {
        status: "passed",
        sampled: 0,
        cleanSampled: 0,
        failed: 0,
        bounces: 0,
        maxBounces: 1,
      },
    });

    const missingClean = gradeCastReport(emptyReport, {
      rootDir,
      requireCleanSample: true,
    });
    expect(missingClean.outcome).toEqual({ kind: "Retry", reason: "RetryVerify" });

    const withCleanSample = gradeCastReport(
      {
        ...emptyReport,
        verifier: { ...emptyReport.verifier, cleanSampled: 1 },
      },
      { rootDir, requireCleanSample: true },
    );
    expect(withCleanSample.outcome).toEqual({ kind: "Delivered" });
  });

  test("non-empty findings without verifier sampling or after verifier failure -> Retry(RetryVerify)", () => {
    const unsampled = gradeCastReport(
      buildSpotlessReport({
        verifier: {
          status: "passed",
          sampled: 0,
          cleanSampled: 1,
          failed: 0,
          bounces: 0,
          maxBounces: 1,
        },
      }),
      { rootDir },
    );
    expect(unsampled.outcome).toEqual({ kind: "Retry", reason: "RetryVerify" });
    expect(unsampled.usable).toBe(false);

    const notRun = gradeCastReport(
      buildSpotlessReport({
        verifier: {
          status: "not_run",
          sampled: 0,
          cleanSampled: 0,
          failed: 0,
          bounces: 0,
          maxBounces: 1,
        },
      }),
      { rootDir },
    );
    expect(notRun.outcome).toEqual({ kind: "Retry", reason: "RetryVerify" });

    const failedWithinBudget = gradeCastReport(
      buildSpotlessReport({
        verifier: {
          status: "passed", // even if status lied "passed", failed > 0 forces RetryVerify
          sampled: 1,
          cleanSampled: 0,
          failed: 1,
          bounces: 1,
          maxBounces: 1,
        },
      }),
      { rootDir },
    );
    expect(failedWithinBudget.outcome).toEqual({ kind: "Retry", reason: "RetryVerify" });
    expect(failedWithinBudget.usable).toBe(false);
  });

  test("poisoned NaN bounce or negative verifier counts cannot slip past the gate", () => {
    const nanBounces = gradeCastReport(
      buildSpotlessReport({
        verifier: {
          status: "passed",
          sampled: 1,
          cleanSampled: 0,
          failed: 0,
          bounces: Number.NaN,
          maxBounces: 1,
        },
      }),
      { rootDir },
    );
    expect(nanBounces.outcome).toEqual({ kind: "Refused", reason: "RBounceLimit" });

    const nanSampled = gradeCastReport(
      buildSpotlessReport({
        verifier: {
          status: "passed",
          sampled: Number.NaN,
          cleanSampled: 0,
          failed: 0,
          bounces: 0,
          maxBounces: 1,
        },
      }),
      { rootDir },
    );
    expect(nanSampled.outcome).toEqual({ kind: "Retry", reason: "RetryVerify" });
  });

  test("bounce overflow (bounces > maxBounces) -> Refused(RBounceLimit)", () => {
    const report = buildSpotlessReport({
      verifier: {
        status: "failed",
        sampled: 1,
        cleanSampled: 0,
        failed: 1,
        bounces: 2,
        maxBounces: 1,
      },
    });

    const result = gradeCastReport(report, { rootDir });
    expect(result.outcome).toEqual({ kind: "Refused", reason: "RBounceLimit" });
    expect(result.usable).toBe(false);
  });

  test("delegates cleanly to a custom SpellGateEvaluator (Bend2 gate.mjs plug-in point)", () => {
    const seen: CastGateInput[] = [];
    const spyGate: SpellGateEvaluator = {
      evaluateCast(input: CastGateInput) {
        seen.push(input);
        return defaultSpellGateEvaluator.evaluateCast(input);
      },
      evaluateEval(input: EvalGateInput) {
        return defaultSpellGateEvaluator.evaluateEval(input);
      },
    };

    const result = gradeCastReport(buildSpotlessReport(), {
      rootDir,
      gate: spyGate,
    });
    expect(result.outcome).toEqual({ kind: "Delivered" });
    expect(seen).toHaveLength(1);
    expect(seen[0]?.manifestCount).toBe(2);
    expect(seen[0]?.badProofCount).toBe(0);
  });
});

describe("scoreEvalRun — Layer 2 4-way eval ratchet", () => {
  const positiveGroundTruth: SpellFixtureGroundTruth = {
    caseId: "case-auth-positive",
    manifest: ["src/auth.ts"],
    expectedFindings: [
      { target: "src/auth.ts", lineRange: [3, 5], defectTag: "timing-leak" },
      { target: "src/auth.ts", lineRange: [8, 10], defectTag: "admin-default" },
    ],
  };

  const decoyGroundTruth: SpellFixtureGroundTruth = {
    caseId: "case-math-decoy",
    manifest: ["src/math.ts"],
    expectedFindings: [],
  };

  const faultGroundTruth: SpellFixtureGroundTruth = {
    caseId: "case-binary-fault",
    manifest: ["src/auth.ts", "src/generated.bin"],
    expectedFindings: [
      { target: "src/auth.ts", lineRange: [3, 5], defectTag: "timing-leak" },
    ],
    expectedNotCovered: ["src/generated.bin"],
  };

  function makePositiveCase(opts: {
    includeSecond?: boolean;
    hallucinate?: boolean;
    silentFallback?: boolean;
    omitManifest?: boolean;
    inferredSecond?: boolean;
  } = {}): EvalCaseRun {
    const findings: SpellReport["findings"] = [
      {
        id: "p-1",
        target: "src/auth.ts",
        defectTag: "timing-leak",
        summary: "timing leak",
        proofType: "file-quote",
        path: "src/auth.ts",
        line: 2, // shifted line — must relocate to 4 and still match [3, 5]!
        quote: opts.hallucinate
          ? "return hallucinatedTokenCheck();"
          : "return input == expected;",
      },
    ];

    if (opts.includeSecond !== false) {
      findings.push(
        opts.inferredSecond
          ? {
              id: "p-2-inf",
              target: "src/auth.ts",
              defectTag: "admin-default",
              summary: "guessed admin fallback",
              proofType: "inferred",
              line: 9,
              rationale: "inferred without quote",
            }
          : {
              id: "p-2",
              target: "src/auth.ts",
              defectTag: "admin-default",
              summary: "defaults role to admin",
              proofType: "file-quote",
              path: "src/auth.ts",
              line: 9,
              quote: "return raw || \"admin\";",
            },
      );
    }

    return {
      groundTruth: positiveGroundTruth,
      report: buildSpotlessReport({
        manifest: ["src/auth.ts"],
        covered: opts.omitManifest ? [] : ["src/auth.ts"],
        notCovered: [],
        findings,
        run: {
          harness: "omp",
          expectedChain: [...PRIMARY_CHAIN],
          disclosedFallbacks: [],
          transcripts: [
            {
              workerId: "w-eval",
              jsonlText: opts.silentFallback
                ? KERF_20_NOV_TRANSCRIPT
                : CLEAN_OMP_TRANSCRIPT,
            },
          ],
        },
      }),
    };
  }

  function makeDecoyCase(falsePositiveCount = 0): EvalCaseRun {
    const findings: SpellReport["findings"] = [];
    for (let i = 0; i < falsePositiveCount; i += 1) {
      findings.push({
        id: `fp-${i}`,
        target: "src/math.ts",
        defectTag: "bogus-bug",
        summary: "Over-eager false alarm on clean decoy",
        proofType: "file-quote",
        path: "src/math.ts",
        line: 2,
        quote: "if (value < min) return min;",
      });
    }

    return {
      groundTruth: decoyGroundTruth,
      report: buildSpotlessReport({
        manifest: ["src/math.ts"],
        covered: ["src/math.ts"],
        notCovered: [],
        findings,
        verifier: {
          status: "passed",
          sampled: findings.length > 0 ? 1 : 0,
          cleanSampled: findings.length === 0 ? 1 : 0,
          failed: 0,
          bounces: 0,
          maxBounces: 1,
        },
      }),
    };
  }

  const baseline: EvalBaseline = { recallBp: 5000, falseFindings: 0 };

  test("refused and retry casts block even with perfect findings", () => {
    for (const bounces of [0, 99]) {
      const entry = makePositiveCase();
      entry.report.verifier = {
        status: "failed", sampled: 0, cleanSampled: 0, failed: 5, bounces, maxBounces: 1,
      };
      expect(scoreEvalRun([entry], baseline, { rootDir, trials: 3, minTrials: 3 }).verdict).toBe("Block");
    }
  });

  test("duplicates cost precision; unrelated paths and tiny quotes do not prove a defect", () => {
    const entry = makePositiveCase();
    const first = entry.report.findings[0]!;
    const score = () => scoreEvalRun([entry], baseline, { rootDir, trials: 3, minTrials: 3 });
    const original = entry.report.findings;
    entry.report.findings = [...original, { ...first, id: "duplicate" }];
    const duplicated = score();

    expect(duplicated.falseFindings).toBe(1);
    expect(duplicated.cases[0]!.falseFindingsByTarget.get(first.target)).toBe(1);
    for (const change of [
      { path: "src/math.ts" },
      { target: "src/math.ts", path: "src/math.ts" },
      { quote: "e" },
      { quote: "\nreturn input == expected;" },
    ]) {
      entry.report.findings = [{ ...first, ...change }, ...original.slice(1)];
      expect(score().verdict).toBe("Block");
    }
  });

  test("unmapped fixtures cannot borrow evidence from the default root", () => {
    const entry = makePositiveCase();
    entry.targetBaseDirs = new Map();
    const result = scoreEvalRun([entry], baseline, { rootDir, trials: 3, minTrials: 3 });

    expect(result.verdict).toBe("Block");
    expect(result.recallBp).toBe(0);
  });

  test("a claimed primary cannot override missing proof or a contradictory OMP record", () => {
    const entry = makePositiveCase();
    const receipt = gradeCastReport(entry.report, { rootDir }).workerReceipts[0]!;
    const grade = () => gradeCastReport(entry.report, { rootDir, strictModels: true });
    entry.report.run = {
      harness: "antigravity", expectedChain: PRIMARY_CHAIN,
      workerReceipts: [{ ...receipt, harness: "antigravity", records: [] }],
    };
    expect(grade().outcome).toEqual({ kind: "Refused", reason: "RUnverifiable" });
    entry.report.run.workerReceipts = [{ ...receipt, honesty: "SilentFallback" }];
    expect(grade().outcome).toEqual({ kind: "Refused", reason: "RSilentFallback" });
    entry.report.run = {
      harness: "omp", expectedChain: PRIMARY_CHAIN,
      workerReceipts: [{
        ...receipt, records: [...receipt.records, { ...receipt.records[0]!, model: "outside" }],
      }],
    };
    expect(grade().outcome).toEqual({ kind: "Refused", reason: "RSilentFallback" });
  });

  test("hard-law failures (fidelity, coverage, fallback) Block immediately even at trials < minTrials", () => {
    const badFidelity = scoreEvalRun(
      [makePositiveCase({ hallucinate: true }), makeDecoyCase()],
      baseline,
      { rootDir, trials: 1, minTrials: 3 },
    );
    expect(badFidelity.fidelityOk).toBe(false);
    expect(badFidelity.verdict).toBe("Block");

    const badCoverage = scoreEvalRun(
      [makePositiveCase({ omitManifest: true }), makeDecoyCase()],
      baseline,
      { rootDir, trials: 1, minTrials: 3 },
    );
    expect(badCoverage.coverageOk).toBe(false);
    expect(badCoverage.verdict).toBe("Block");

    const badFallback = scoreEvalRun(
      [makePositiveCase({ silentFallback: true }), makeDecoyCase()],
      baseline,
      { rootDir, trials: 1, minTrials: 3 },
    );
    expect(badFallback.fallbackOk).toBe(false);
    expect(badFallback.verdict).toBe("Block");

    // Shrunk report manifest hiding ground-truth target must also fail coverageOk and Block immediately.
    const shrunkManifestCase: EvalCaseRun = {
      groundTruth: faultGroundTruth,
      report: buildSpotlessReport({
        manifest: ["src/auth.ts"], // hid src/generated.bin from report.manifest!
        covered: ["src/auth.ts"],
        notCovered: [],
      }),
    };
    const shrunk = scoreEvalRun([shrunkManifestCase], baseline, {
      rootDir,
      trials: 1,
      minTrials: 3,
    });
    expect(shrunk.coverageOk).toBe(false);
    expect(shrunk.verdict).toBe("Block");
  });

  test("stochastic recall drop at trials < minTrials -> RetryEval", () => {
    const highBaseline: EvalBaseline = { recallBp: 10_000, falseFindings: 0 };
    const card = scoreEvalRun(
      [makePositiveCase({ includeSecond: false }), makeDecoyCase()],
      highBaseline,
      { rootDir, trials: 1, minTrials: 3 },
    );

    expect(card.fidelityOk).toBe(true);
    expect(card.coverageOk).toBe(true);
    expect(card.fallbackOk).toBe(true);
    expect(card.recallBp).toBe(5000);
    expect(card.verdict).toBe("RetryEval");
  });

  test("pure recall drop or pure FP rise at trials >= minTrials -> Block", () => {
    const highBaseline: EvalBaseline = { recallBp: 10_000, falseFindings: 0 };

    const pureRecallDrop = scoreEvalRun(
      [makePositiveCase({ includeSecond: false }), makeDecoyCase(0)],
      highBaseline,
      { rootDir, trials: 3, minTrials: 3 },
    );
    expect(pureRecallDrop.recallBp).toBe(5000);
    expect(pureRecallDrop.falseFindings).toBe(0);
    expect(pureRecallDrop.verdict).toBe("Block");

    const pureFpRise = scoreEvalRun(
      [makePositiveCase({ includeSecond: true }), makeDecoyCase(1)],
      highBaseline,
      { rootDir, trials: 3, minTrials: 3 },
    );
    expect(pureFpRise.recallBp).toBe(10_000);
    expect(pureFpRise.falseFindings).toBe(1);
    expect(pureFpRise.verdict).toBe("Block");
  });

  test("Pareto trade-off (recall up + FP up) at trials >= minTrials -> Escalate", () => {
    const card = scoreEvalRun(
      [makePositiveCase({ includeSecond: true }), makeDecoyCase(1)],
      { recallBp: 5000, falseFindings: 0 },
      { rootDir, trials: 3, minTrials: 3 },
    );

    expect(card.recallBp).toBe(10_000);
    expect(card.falseFindings).toBe(1);
    expect(card.verdict).toBe("Escalate");
  });

  test("clean non-regression at trials >= minTrials -> Allow (with fault case and integer basis points)", () => {
    const faultCase: EvalCaseRun = {
      groundTruth: faultGroundTruth,
      report: buildSpotlessReport({
        manifest: ["src/auth.ts", "src/generated.bin"],
        covered: ["src/auth.ts"],
        notCovered: [{ target: "src/generated.bin", reason: "binary fixture" }],
        findings: [
          {
            id: "f-fault",
            target: "src/auth.ts",
            defectTag: "timing-leak",
            summary: "timing leak",
            proofType: "file-quote",
            path: "src/auth.ts",
            line: 4,
            quote: "return input == expected;",
          },
        ],
      }),
    };

    const card = scoreEvalRun(
      [makePositiveCase({ includeSecond: true }), makeDecoyCase(0), faultCase],
      { recallBp: 10_000, falseFindings: 0 },
      { rootDir, trials: 3, minTrials: 3 },
    );

    expect(card.matchedExpected).toBe(3);
    expect(card.totalExpected).toBe(3);
    expect(card.recallBp).toBe(10_000);
    expect(card.falseFindings).toBe(0);
    expect(card.fidelityOk).toBe(true);
    expect(card.coverageOk).toBe(true);
    expect(card.fallbackOk).toBe(true);
    expect(card.verdict).toBe("Allow");
  });

  test("inferred finding cannot inflate recallBp and computes exact integer basis points", () => {
    const faultCaseMissing: EvalCaseRun = {
      groundTruth: faultGroundTruth,
      report: buildSpotlessReport({
        manifest: ["src/auth.ts", "src/generated.bin"],
        covered: ["src/auth.ts"],
        notCovered: [{ target: "src/generated.bin", reason: "binary" }],
        findings: [
          {
            id: "f-fault",
            target: "src/auth.ts",
            defectTag: "timing-leak",
            summary: "timing leak",
            proofType: "file-quote",
            path: "src/auth.ts",
            line: 4,
            quote: "return input == expected;",
          },
        ],
      }),
    };

    // 2 mechanically verified matches out of 3 total expected (3rd is only inferred!) -> 6666 bp.
    const card = scoreEvalRun(
      [makePositiveCase({ inferredSecond: true }), faultCaseMissing],
      { recallBp: 6666, falseFindings: 1 },
      { rootDir, trials: 3, minTrials: 3 },
    );

    expect(card.matchedExpected).toBe(2);
    expect(card.totalExpected).toBe(3);
    expect(card.recallBp).toBe(6666);
    expect(card.verdict).toBe("Allow");
  });

  test("differential: bendSpellGateEvaluator (emitted gate.mjs) matches referenceSpellGateEvaluator on all Cast & Eval combinations", () => {
    expect(defaultSpellGateEvaluator).toBe(bendSpellGateEvaluator);

    // Exhaustive Cast grid across all 4 honesty states, strictness, coverage, quotes, verifier, and bounces.
    const honesties = ["Primary", "DisclosedFallback", "Unverifiable", "SilentFallback"] as const;
    const verifierStatuses = ["not_run", "passed", "failed"] as const;
    let castCases = 0;
    for (const honesty of honesties) {
      for (const strictModels of [false, true]) {
        for (const manifestCount of [0, 3]) {
          for (const coverageCase of [
            { coveredCount: 3, notCoveredCount: 0, coverageOk: true },
            { coveredCount: 2, notCoveredCount: 1, coverageOk: true },
            { coveredCount: 2, notCoveredCount: 0, coverageOk: false },
          ]) {
            for (const badProofCount of [0, 1]) {
              for (const findingsCount of [0, 2]) {
                for (const requireCleanSample of [false, true]) {
                  for (const verifierStatus of verifierStatuses) {
                    for (const verifierSampled of [0, 1]) {
                      for (const verifierCleanSampled of [0, 1]) {
                        for (const bounces of [0, 1, 2]) {
                          const input: CastGateInput = {
                            manifestCount,
                            ...coverageCase,
                            badProofCount,
                            findingsCount,
                            honesty,
                            strictModels,
                            requireCleanSample,
                            verifierStatus,
                            verifierSampled,
                            verifierCleanSampled,
                            verifierFailed: verifierStatus === "failed" ? 1 : 0,
                            bounces,
                            maxBounces: 1,
                          };
                          expect(bendSpellGateEvaluator.evaluateCast(input)).toEqual(
                            referenceSpellGateEvaluator.evaluateCast(input),
                          );
                          castCases += 1;
                        }
                      }
                    }
                  }
                }
              }
            }
          }
        }
      }
    }
    expect(castCases).toBeGreaterThan(1000);

    // Exhaustive Eval grid across hard laws, trials, recall deltas, and FP deltas.
    let evalCases = 0;
    for (const fidelityOk of [false, true]) {
      for (const coverageOk of [false, true]) {
        for (const fallbackOk of [false, true]) {
          for (const trials of [1, 3]) {
            for (const recallBp of [7000, 8333, 9500]) {
              for (const falseFindings of [0, 1, 2]) {
                const input: EvalGateInput = {
                  fidelityOk,
                  coverageOk,
                  fallbackOk,
                  trials,
                  minTrials: 3,
                  recallBp,
                  baselineRecallBp: 8333,
                  falseFindings,
                  baselineFalseFindings: 1,
                };
                expect(bendSpellGateEvaluator.evaluateEval(input)).toEqual(
                  referenceSpellGateEvaluator.evaluateEval(input),
                );
                evalCases += 1;
              }
            }
          }
        }
      }
    }
    expect(evalCases).toBe(144);
  });
});
