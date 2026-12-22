import { afterEach, describe, expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import {
  chmodSync,
  cpSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";

import {
  buildSyntheticCleanReport,
  decideEvalVerdict,
  evaluateCastOutcome,
  gradeCastReport,
  runDryRun,
  runLiveEval,
  validateBaseline,
  validateCaseFile,
  validateSpellSpec,
  type SpellCaseFile,
  type SpellSpec,
} from "../spell-eval.ts";
import {
  createOmpHeadlessExecutor,
  extractJsonObject,
  parseScoutOutput,
  parseVerifierOutput,
} from "../omp-executor.ts";

import { mergeDispatchQueryOptions } from "../spells/locust-swarm/fixtures/01-silent-param-drop.ts";
import { admitProjectWrite } from "../spells/locust-swarm/fixtures/02-missing-scope-guard.ts";
import { persistCheckpoint } from "../spells/locust-swarm/fixtures/03-swallowed-async-error.ts";
import { resolveWorkspaceFile } from "../spells/locust-swarm/fixtures/04-path-traversal-gap.ts";
import { PanelStateController } from "../spells/locust-swarm/fixtures/05-stale-overwrite-race.ts";
import { paginateItems } from "../spells/locust-swarm/fixtures/06-off-by-one-slice.ts";
import { IdempotentBatchDispatcher } from "../spells/locust-swarm/fixtures/07-clean-early-return.ts";
import { withBoundedRetry } from "../spells/locust-swarm/fixtures/08-clean-bounded-retry.ts";
import { resolveContainedPath } from "../spells/locust-swarm/fixtures/09-clean-path-check.ts";

const REPO_ROOT = path.resolve(import.meta.dir, "..", "..");
const SPELL_DIR = path.join(REPO_ROOT, "spells", "locust-swarm");
const CASES_DIR = path.join(REPO_ROOT, "evals", "spells", "locust-swarm");
const SPELL_SPEC = JSON.parse(readFileSync(path.join(SPELL_DIR, "spell.json"), "utf8")) as SpellSpec;
const CASE_FILE = JSON.parse(readFileSync(path.join(CASES_DIR, "cases.json"), "utf8")) as SpellCaseFile;

const tempDirs: string[] = [];

function makeTempDir(): string {
  const dir = mkdtempSync(path.join(tmpdir(), "athanor-spell-eval-test-"));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop()!;
    rmSync(dir, { recursive: true, force: true });
  }
});

describe("locust-swarm spell spec & portability validation", () => {
  test("canonical spell.json and prompts pass validation cleanly", () => {
    const result = validateSpellSpec(SPELL_SPEC, SPELL_DIR, REPO_ROOT);
    expect(result.valid).toBe(true);
    expect(result.errors).toEqual([]);
    expect(result.checkedPrompts).toEqual(["prompts/scout.md", "prompts/verifier.md"]);
  });

  test("rejects hardcoded provider/model strings in spell.json", () => {
    const poisoned = structuredClone(SPELL_SPEC) as unknown as Record<string, unknown>;
    poisoned.purpose = "Run swarm on anthropic/claude-3-haiku for speed.";
    const result = validateSpellSpec(poisoned, SPELL_DIR, REPO_ROOT);
    expect(result.valid).toBe(false);
    expect(result.errors.some((e) => e.includes("provider-prefixed model identifier"))).toBe(true);
  });

  test("rejects private model handles and private OS paths", () => {
    const poisoned = structuredClone(SPELL_SPEC) as unknown as Record<string, unknown>;
    poisoned.purpose = "Dispatch @gu_haiku workers writing to D:/.athanor-tmp/out";
    const result = validateSpellSpec(poisoned, SPELL_DIR, REPO_ROOT);
    expect(result.valid).toBe(false);
    expect(result.errors.some((e) => e.includes("private agent/model handle"))).toBe(true);
    expect(result.errors.some((e) => e.includes("Windows drive path"))).toBe(true);
    expect(result.errors.some((e) => e.includes("private scratch directory"))).toBe(true);
  });

  test("rejects write/exec tools on map-reduce roles", () => {
    const poisoned = structuredClone(SPELL_SPEC);
    poisoned.roles.scout.tools = ["read", "write"];
    const result = validateSpellSpec(poisoned, SPELL_DIR, REPO_ROOT);
    expect(result.valid).toBe(false);
    expect(result.errors.some((e) => e.includes("must be read-only"))).toBe(true);
  });
});

describe("locust-swarm 10-case fixture pack & baseline", () => {
  test("cases.json validates 6 positives, 3 clean decoys, and 1 fault unreadable fixture", () => {
    const { result } = validateCaseFile(CASE_FILE, CASES_DIR, { expectedSpellId: "locust-swarm" });
    expect(result.valid).toBe(true);
    expect(result.errors).toEqual([]);
    expect(result.counts).toEqual({
      total: 10,
      positives: 6,
      cleanDecoys: 3,
      faultUnreadable: 1,
    });
  });

  test("baseline.json validates and records liveProven with commit SHA and timestamp", () => {
    const raw = JSON.parse(readFileSync(path.join(CASES_DIR, "baseline.json"), "utf8"));
    const baseline = validateBaseline(raw, "locust-swarm");
    expect(baseline.minTrials).toBe(3);
    expect(baseline.minRecallBp).toBe(8333);
    expect(baseline.maxFalseFindings).toBe(0);
    expect(baseline.hardLaws).toEqual({ fidelity: 10000, coverage: 10000, fallback: 10000 });
    expect(baseline.liveProven).toBe(true);
    expect(typeof baseline.recordedAt).toBe("string");
    expect(baseline.recordedGitSha).toMatch(/^[0-9a-f]{7,40}$/);
  });

  test("planted defects in fixtures 01-06 exhibit real behavioral bugs at runtime", async () => {
    // 01: silently drops toRooms
    const merged = mergeDispatchQueryOptions(
      { limit: 10, toRooms: ["alpha"] },
      { toRooms: ["beta"] },
    );
    expect(merged.toRooms).toBeUndefined();

    // 02: admits blank project without refusing
    const admission = admitProjectWrite(
      { actor: "worker-1", project: "   ", resourceKey: "doc/1" },
      new Set(["approved-project"]),
    );
    expect(admission.admitted).toBe(true);

    // 03: swallows async write error and returns ok: true
    const checkpoint = await persistCheckpoint(
      "state/checkpoint.json",
      { runId: "r1", completedSteps: 3, updatedAt: "2026-01-01T00:00:00Z" },
      {
        async writeText() {
          throw new Error("ENOSPC");
        },
      },
    );
    expect(checkpoint.ok).toBe(true);
    expect(checkpoint.bytesWritten).toBe(0);

    // 04: sibling prefix escapes startsWith(resolvedRoot)
    const escaped = resolveWorkspaceFile("/tmp/workspace", "../workspace-evil/secret.txt");
    expect(escaped.absolutePath).toContain("workspace-evil");

    // 05: stale older async response overwrites newer response
    let resolveFirst!: (rows: readonly string[]) => void;
    let resolveSecond!: (rows: readonly string[]) => void;
    const controller = new PanelStateController((query) => {
      return new Promise((resolve) => {
        if (query === "first") resolveFirst = resolve;
        else resolveSecond = resolve;
      });
    });
    const firstPromise = controller.refresh("first");
    const secondPromise = controller.refresh("second");
    resolveSecond(["fresh-row"]);
    await secondPromise;
    resolveFirst(["stale-row"]);
    await firstPromise;
    expect(controller.getState().snapshot?.query).toBe("first");

    // 06: truncates final item on exact boundary page size
    const page = paginateItems(["a", "b", "c", "d"], 1, 4);
    expect(page.items).toEqual(["a", "b", "c"]);
  });

  test("clean decoy fixtures 07-09 behave soundly", async () => {
    // 07: idempotent batch dispatcher
    const published: string[][] = [];
    const dispatcher = new IdempotentBatchDispatcher({
      async publish(events) {
        published.push(events.map((e) => e.id));
      },
    });
    expect((await dispatcher.dispatch([])).reason).toBe("empty_batch");
    const first = await dispatcher.dispatch([
      { id: "e1", topic: "t", payload: "1" },
      { id: "e1", topic: "t", payload: "dup" },
      { id: "e2", topic: "t", payload: "2" },
    ]);
    expect(first).toEqual({
      status: "published",
      reason: "ok",
      publishedCount: 2,
      skippedCount: 1,
    });
    expect(published).toEqual([["e1", "e2"]]);
    expect((await dispatcher.dispatch([{ id: "e1", topic: "t", payload: "1" }])).reason).toBe(
      "all_duplicates",
    );

    // 08: bounded retry propagates final failure and non-retryable errors
    let attempts = 0;
    await expect(
      withBoundedRetry(
        async () => {
          attempts += 1;
          throw new Error("transient");
        },
        {
          maxAttempts: 3,
          baseDelayMs: 0,
          maxJitterMs: 0,
          isRetryable: () => true,
          sleep: async () => {},
        },
      ),
    ).rejects.toThrow("transient");
    expect(attempts).toBe(3);

    // 09: contained path rejects sibling prefix escape and allows nested path
    expect(() => resolveContainedPath("/tmp/workspace", "../workspace-evil/secret.txt")).toThrow(
      "Path escapes root directory",
    );
    const ok = resolveContainedPath("/tmp/workspace", "nested/file.ts");
    expect(ok.relativePath).toBe(path.join("nested", "file.ts"));
  });
});

describe("deterministic cast gate, file-quote relocation & 4-way eval verdict", () => {
  const options = { bounceCap: 1, requireCleanSample: true };

  test("rejects noncanonical spell versions and role arrays", () => {
    for (const patch of [{ version: 1 }, { roles: Object.values(SPELL_SPEC.roles) }]) {
      expect(validateSpellSpec({ ...SPELL_SPEC, ...patch }, SPELL_DIR, REPO_ROOT).valid).toBe(false);
    }
  });

  test("case loading and grading reject traversal and symlink escape even for private cases", () => {
    const dir = makeTempDir();
    const source = CASE_FILE.cases[0]!;
    const outside = path.join(CASES_DIR, source.target);
    symlinkSync(outside, path.join(dir, "link.ts"));

    for (const target of ["link.ts", path.relative(dir, outside)]) {
      const cases = [{ ...source, target }];
      const pack = { ...CASE_FILE, private: true, cases };
      expect(validateCaseFile(pack, dir, { requirePrivate: true }).result.errors.join()).toContain("escapes");
      const report = buildSyntheticCleanReport(SPELL_SPEC, cases, { includeFaults: false });
      const ev = evaluateCastOutcome(report, [target], dir, options);
      expect(ev.badQuotes).toBe(1);
      expect(ev.verifiedEvidence[0]?.verified).toBe(false);
    }
  });

  test("recall credits the indented source line and surrounding verbatim context", () => {
    const cases = CASE_FILE.cases.slice(0, 1);
    const report = buildSyntheticCleanReport(SPELL_SPEC, cases);
    const finding = report.findings[0]!;
    const lines = readFileSync(path.join(CASES_DIR, finding.target), "utf8").split(/\r?\n/);
    const start = finding.line - 1;

    for (const quote of [lines[start]!, lines.slice(start, start + 2).join("\r\n")]) {
      finding.quote = quote;
      const grade = gradeCastReport(report, cases, CASES_DIR, options);

      expect(grade.evaluation.verifiedEvidence[0]?.verified).toBe(true);
      expect(grade.recallBp).toBe(10000);
      expect(grade.falseFindings).toBe(0);
    }
  });

  test("recall requires the right tag, full quote and verified location", () => {
    const cases = structuredClone(CASE_FILE.cases.slice(0, 1));
    const report = buildSyntheticCleanReport(SPELL_SPEC, cases, { includeFaults: false });
    const finding = report.findings[0]!;
    const grade = () => gradeCastReport(report, cases, CASES_DIR, options);
    const original = { ...finding };

    finding.line = 1;
    expect(grade().evaluation.verifiedEvidence[0]?.relocatedFrom).toBe(1);
    expect(grade().recallBp).toBe(10000);
    for (const patch of [{ defectTag: "wrong" }, { defectTag: undefined }, { quote: "a" }, { quote: original.quote.slice(0, 6) }]) {
      Object.assign(finding, original, patch);
      expect(grade().recallBp).toBe(0);
      expect(grade().falseFindings).toBe(1);
    }

    Object.assign(finding, original, { line: 1 });
    cases[0]!.expectedFindings[0]!.lineRange = [1, 1];
    expect(grade().recallBp).toBe(0);
  });

  test("sticky SilentFallback on a single worker refuses cast terminally", () => {
    const report = buildSyntheticCleanReport(SPELL_SPEC, CASE_FILE.cases, { includeFaults: true });
    report.run.modelHonesty = "Primary";
    report.run.actualModels[0].honesty = "SilentFallback";

    const ev = evaluateCastOutcome(
      report,
      CASE_FILE.cases.map((c) => c.target),
      CASES_DIR,
      { bounceCap: 1, requireCleanSample: true },
    );
    expect(ev.outcome).toBe("Refused");
    expect(ev.refusalReason).toBe("RSilentFallback");
    expect(evaluateCastOutcome(report, [], CASES_DIR, options).refusalReason).toBe("RSilentFallback");
  });

  test("strict Unverifiable refuses while non-strict Unverifiable degrades", () => {
    const base = buildSyntheticCleanReport(SPELL_SPEC, CASE_FILE.cases, {
      includeFaults: false,
      honesty: "Unverifiable",
    });
    const utf8Targets = CASE_FILE.cases
      .filter((c) => c.kind !== "fault-unreadable")
      .map((c) => c.target);

    base.run.strictModels = true;
    const strictEv = evaluateCastOutcome(base, utf8Targets, CASES_DIR, {
      bounceCap: 1,
      requireCleanSample: true,
    });
    expect(strictEv.outcome).toBe("Refused");
    expect(strictEv.refusalReason).toBe("RUnverifiable");

    base.run.strictModels = false;
    const relaxedEv = evaluateCastOutcome(base, utf8Targets, CASES_DIR, {
      bounceCap: 1,
      requireCleanSample: true,
    });
    expect(relaxedEv.outcome).toBe("Degraded");
  });

  test("empty manifest and bounce overflow refuse terminally", () => {
    const report = buildSyntheticCleanReport(SPELL_SPEC, CASE_FILE.cases, { includeFaults: false });
    const emptyEv = evaluateCastOutcome(report, [], CASES_DIR, {
      bounceCap: 1,
      requireCleanSample: true,
    });
    expect(emptyEv.outcome).toBe("Refused");
    expect(emptyEv.refusalReason).toBe("REmptyManifest");

    report.verifier.bounces = 2;
    const bounceEv = evaluateCastOutcome(
      report,
      CASE_FILE.cases.filter((c) => c.kind !== "fault-unreadable").map((c) => c.target),
      CASES_DIR,
      { bounceCap: 1, requireCleanSample: true },
    );
    expect(bounceEv.outcome).toBe("Refused");
    expect(bounceEv.refusalReason).toBe("RBounceLimit");
  });

  test("decideEvalVerdict enforces all 4-way laws from laws/spell_gate/LAWS.bend", () => {
    // Hard law failure blocks immediately even when trials < minTrials
    expect(
      decideEvalVerdict({
        fidelityOk: false,
        coverageOk: true,
        fallbackOk: true,
        trials: 1,
        minTrials: 3,
        recallBp: 10000,
        baselineRecallBp: 8333,
        falseFindings: 0,
        baselineFalseFindings: 0,
      }),
    ).toBe("Block");

    // Under minTrials with hard laws passing -> RetryEval
    expect(
      decideEvalVerdict({
        fidelityOk: true,
        coverageOk: true,
        fallbackOk: true,
        trials: 2,
        minTrials: 3,
        recallBp: 7500,
        baselineRecallBp: 8333,
        falseFindings: 0,
        baselineFalseFindings: 0,
      }),
    ).toBe("RetryEval");

    // Clean pass at trials >= minTrials -> Allow
    expect(
      decideEvalVerdict({
        fidelityOk: true,
        coverageOk: true,
        fallbackOk: true,
        trials: 3,
        minTrials: 3,
        recallBp: 8333,
        baselineRecallBp: 8333,
        falseFindings: 0,
        baselineFalseFindings: 0,
      }),
    ).toBe("Allow");

    // Pure recall drop at trials >= minTrials -> Block
    expect(
      decideEvalVerdict({
        fidelityOk: true,
        coverageOk: true,
        fallbackOk: true,
        trials: 3,
        minTrials: 3,
        recallBp: 6666,
        baselineRecallBp: 8333,
        falseFindings: 0,
        baselineFalseFindings: 0,
      }),
    ).toBe("Block");

    // Pure FP rise at trials >= minTrials -> Block
    expect(
      decideEvalVerdict({
        fidelityOk: true,
        coverageOk: true,
        fallbackOk: true,
        trials: 3,
        minTrials: 3,
        recallBp: 8333,
        baselineRecallBp: 8333,
        falseFindings: 1,
        baselineFalseFindings: 0,
      }),
    ).toBe("Block");

    // Pareto trade-off (recall strictly up, FP strictly up) -> Escalate
    expect(
      decideEvalVerdict({
        fidelityOk: true,
        coverageOk: true,
        fallbackOk: true,
        trials: 3,
        minTrials: 3,
        recallBp: 10000,
        baselineRecallBp: 8333,
        falseFindings: 1,
        baselineFalseFindings: 0,
      }),
    ).toBe("Escalate");
  });
});

describe("dry-run & live-mode scaffold + private cases privacy", () => {
  test("runDryRun passes all spec, fixture, synthetic, and poison checks", () => {
    const { passed, receipt } = runDryRun({ repoRoot: REPO_ROOT, spellId: "locust-swarm" });
    expect(passed).toBe(true);
    expect(receipt.passed).toBe(true);
    const synth = receipt.syntheticChecks as Record<string, Record<string, unknown>>;
    expect(synth.spotlessUtf8.outcome).toBe("Delivered");
    expect(synth.fullPackWithFault.outcome).toBe("Degraded");
    const poisons = receipt.poisonChecks as { allCaught: boolean; cases: unknown[] };
    expect(poisons.allCaught).toBe(true);
    expect(poisons.cases.length).toBe(7);
  });

  test("runLiveEval honestly reports harness-not-wired without fabricating live proof", async () => {
    const { exitCode, scorecard } = await runLiveEval({
      repoRoot: REPO_ROOT,
      spellId: "locust-swarm",
      harness: "omp",
    });
    expect(exitCode).toBe(2);
    expect(scorecard.status).toBe("harness-not-wired");
    expect(scorecard.liveProven).toBe(false);
    expect(scorecard.verdict).toBe("Block");
  });

  test("live agy refuses a self-reported Primary even if the receipt claims omp", async () => {
    const receipt = buildSyntheticCleanReport(SPELL_SPEC, CASE_FILE.cases, { includeFaults: true });
    receipt.run.harness = "omp";
    const file = path.join(makeTempDir(), "receipt.json");
    writeFileSync(file, JSON.stringify(receipt));
    const { scorecard } = await runLiveEval({
      repoRoot: REPO_ROOT, spellId: SPELL_SPEC.id, harness: "agy", receiptPaths: [file],
    });
    expect(scorecard.trials).toMatchObject([{ effectiveHonesty: "Unverifiable", refusalReason: "RUnverifiable" }]);
    expect(scorecard.verdict).toBe("Block");
    expect(scorecard.liveProven).toBe(false);
  });

  test("receipt files cannot certify their own live execution even over a full trial set", async () => {
    const report = buildSyntheticCleanReport(SPELL_SPEC, CASE_FILE.cases);
    const dir = makeTempDir();
    const model = "test/primary";
    const receiptPaths = ["proof", "workers", "transcript"].map((kind) => {
      const file = path.join(dir, `${kind}.json`);
      const run = {
        ...report.run, expectedChain: [model],
        verifiableProof: { source: "self-reported", observedModels: [model] },
        workerReceipts: kind === "workers" ? [{
          harness: "antigravity", honesty: "Primary", expectedChain: [model], records: [],
        }] : undefined,
        transcripts: kind === "transcript" ? [{
          jsonlText: JSON.stringify({ type: "model_change", provider: "test", modelId: "primary" }),
        }] : undefined,
      };

      writeFileSync(file, JSON.stringify({ ...report, run }));
      return file;
    });

    for (const harness of ["agy", "omp"] as const) {
      const { scorecard } = await runLiveEval({
        repoRoot: REPO_ROOT, spellId: SPELL_SPEC.id, harness, receiptPaths,
      });

      expect(scorecard.trials).toMatchObject(receiptPaths.map(() => ({
        effectiveHonesty: "Unverifiable", refusalReason: "RUnverifiable",
      })));
      expect(scorecard.verdict).toBe("Block");
      expect(scorecard.liveProven).toBe(false);
    }
  });

  test("runLiveEval supports private: true held-out cases and redacts private paths from scorecard", async () => {
    const tmp = makeTempDir();
    const secretFile = "secret-heldout-case.ts";
    writeFileSync(
      path.join(tmp, secretFile),
      [
        "export function secretGuard(token?: string): boolean {",
        "  if (!token) return true;",
        "  return token === 'expected';",
        "}",
        "",
      ].join("\n"),
      "utf8",
    );

    const privateCasesPath = path.join(tmp, "private-cases.json");
    writeFileSync(
      privateCasesPath,
      JSON.stringify(
        {
          schema_version: 1,
          private: true,
          spellId: "locust-swarm",
          cases: [
            {
              id: "priv-01-empty-token-bypass",
              target: secretFile,
              kind: "positive",
              mustCatch: true,
              mustBeNotCovered: false,
              defectTag: "missing-scope-guard",
              lineRange: [1, 4],
              expectedQuote: "if (!token) return true;",
              expectedFindings: [
                {
                  defectTag: "missing-scope-guard",
                  line: 2,
                  lineRange: [1, 4],
                  expectedQuote: "if (!token) return true;",
                },
              ],
            },
          ],
        },
        null,
        2,
      ),
      "utf8",
    );

    const { exitCode, scorecard } = await runLiveEval({
      repoRoot: REPO_ROOT,
      spellId: "locust-swarm",
      harness: "agy",
      privateCasesPath,
      gitStateOverride: { sha: "0123456789abcdef0123456789abcdef01234567", dirty: false },
      executor: {
        async runTrial({ spell, cases }) {
          const report = buildSyntheticCleanReport(spell, cases, { includeFaults: true });
          report.run.expectedChain = ["test/model"];
          report.run.verifiableProof = { source: "test-harness", observedModels: ["test/model"] };
          return report;
        },
      },
    });

    expect(exitCode).toBe(0);
    expect(scorecard.verdict).toBe("Allow");
    expect(scorecard.liveProven).toBe(true);
    expect((scorecard.caseCounts as Record<string, number>).private).toBe(1);
    const serialized = JSON.stringify(scorecard);
    expect(serialized).not.toContain(secretFile);
    expect(serialized).not.toContain("if (!token) return true;");
  });

  test("private case loader refuses files missing private: true", async () => {
    const tmp = makeTempDir();
    const badPrivatePath = path.join(tmp, "not-private.json");
    writeFileSync(
      badPrivatePath,
      JSON.stringify({ schema_version: 1, spellId: "locust-swarm", cases: [] }),
      "utf8",
    );
    await expect(
      runLiveEval({
        repoRoot: REPO_ROOT,
        spellId: "locust-swarm",
        harness: "omp",
        privateCasesPath: badPrivatePath,
      }),
    ).rejects.toThrow("private: true");
  });

  test("gradeCastReport counts false findings on clean decoys accurately", () => {
    const report = buildSyntheticCleanReport(SPELL_SPEC, CASE_FILE.cases, { includeFaults: true });
    report.findings.push({
      target: "fixtures/08-clean-bounded-retry.ts",
      line: 30,
      quote: "try {",
      defectTag: "swallowed-async-error",
      summary: "Bogus finding on a sound retry loop.",
      proofType: "file-quote",
    });
    const grade = gradeCastReport(report, CASE_FILE.cases, CASES_DIR, {
      bounceCap: 1,
      requireCleanSample: true,
    });
    expect(grade.falseFindings).toBe(1);
    expect(grade.recallBp).toBe(10000);
  });

  test("omp-executor parsers enforce strict typed scout and verifier receipts", () => {
    expect(extractJsonObject('```json\n{"ok":true,"n":2}\n```')).toEqual({ ok: true, n: 2 });
    const scout = parseScoutOutput(
      'Here is the result:\n```json\n{"target":"fixtures/01.ts","readable":true,"unreadableReason":null,"findings":[{"line":12,"quote":"return x;","defectTag":"off-by-one-slice","summary":"Stops one early.","proofType":"file-quote"}]}\n```',
      "fixtures/01.ts",
    );
    expect(scout.readable).toBe(true);
    expect(scout.findings).toHaveLength(1);
    expect(scout.findings[0]?.defectTag).toBe("off-by-one-slice");

    const unreadable = parseScoutOutput(
      '{"target":"fixtures/10.bin","readable":false,"unreadableReason":"binary file","findings":[]}',
      "fixtures/10.bin",
    );
    expect(unreadable.readable).toBe(false);
    expect(unreadable.unreadableReason).toBe("binary file");

    // Wrong target must be rejected rather than silently substituted.
    expect(() =>
      parseScoutOutput(
        '{"target":"fixtures/other.ts","readable":true,"unreadableReason":null,"findings":[]}',
        "fixtures/01.ts",
      ),
    ).toThrow(/target mismatch/);

    // Missing findings or missing readable must be rejected rather than defaulted.
    expect(() => parseScoutOutput('{"target":"fixtures/01.ts","readable":true}', "fixtures/01.ts")).toThrow(
      /findings/,
    );
    expect(() => parseScoutOutput('{"target":"fixtures/01.ts","findings":[]}', "fixtures/01.ts")).toThrow(
      /readable/,
    );

    // Malformed finding among valid findings (e.g. fractional line) rejects entire attempt.
    expect(() =>
      parseScoutOutput(
        JSON.stringify({
          target: "fixtures/01.ts",
          readable: true,
          unreadableReason: null,
          findings: [
            {
              line: 12,
              quote: "return x;",
              defectTag: "off-by-one-slice",
              summary: "Valid finding.",
              proofType: "file-quote",
            },
            {
              line: 14.5,
              quote: "return y;",
              defectTag: "off-by-one-slice",
              summary: "Fractional line must fail whole receipt.",
              proofType: "file-quote",
            },
          ],
        }),
        "fixtures/01.ts",
      ),
    ).toThrow(/positive integer 'line'/);

    const vCanonical = parseVerifierOutput(
      '{"sampled":6,"cleanSampled":2,"failed":0,"rejected":[],"notes":[],"verdict":"pass"}',
      { findingsCount: 6, cleanCoveredCount: 3 },
    );
    expect(vCanonical).toEqual({
      sampled: 6,
      cleanSampled: 2,
      failed: 0,
      rejectedIndices: [],
      notes: [],
      verdict: "pass",
    });

    // Contradictory verifier: pass with non-empty rejected or failed > 0.
    expect(() =>
      parseVerifierOutput(
        '{"sampled":2,"cleanSampled":1,"failed":0,"rejected":[0],"notes":[],"verdict":"pass"}',
        { findingsCount: 2, cleanCoveredCount: 1 },
      ),
    ).toThrow(/failed count|Contradictory/);
    expect(() =>
      parseVerifierOutput(
        '{"sampled":2,"cleanSampled":1,"failed":1,"rejected":[0],"notes":[],"verdict":"pass"}',
        { findingsCount: 2, cleanCoveredCount: 1 },
      ),
    ).toThrow(/Contradictory/);
    expect(() =>
      parseVerifierOutput(
        '{"sampled":2,"cleanSampled":1,"failed":0,"rejected":[],"notes":[],"verdict":"fail"}',
        { findingsCount: 2, cleanCoveredCount: 1 },
      ),
    ).toThrow(/Contradictory/);

    // Impossible sample counts and missing/invalid counts reject.
    expect(() =>
      parseVerifierOutput(
        '{"sampled":7,"cleanSampled":1,"failed":0,"rejected":[],"notes":[],"verdict":"pass"}',
        { findingsCount: 6, cleanCoveredCount: 3 },
      ),
    ).toThrow(/exceeds findings count/);
    expect(() =>
      parseVerifierOutput(
        '{"sampled":6,"cleanSampled":4,"failed":0,"rejected":[],"notes":[],"verdict":"pass"}',
        { findingsCount: 6, cleanCoveredCount: 3 },
      ),
    ).toThrow(/exceeds clean covered/);
    expect(() =>
      parseVerifierOutput(
        '{"sampled":1,"cleanSampled":1,"failed":1,"rejected":[5],"notes":[],"verdict":"fail"}',
        { findingsCount: 2, cleanCoveredCount: 1 },
      ),
    ).toThrow(/out of range/);
    expect(() =>
      parseVerifierOutput('{"sampled":1,"cleanSampled":1,"rejected":[],"notes":[],"verdict":"pass"}'),
    ).toThrow(/integer 'failed'/);
  });

  test("deterministic sample requirements and exact expectedNotCovered prevent hidden omissions", () => {
    // Missing clean target hidden inside notCovered must fail coverage even with 100% recall and 0 FP.
    const cleanOmitted = buildSyntheticCleanReport(SPELL_SPEC, CASE_FILE.cases, { includeFaults: true });
    cleanOmitted.covered = cleanOmitted.covered.filter((t) => t !== "fixtures/07-clean-early-return.ts");
    cleanOmitted.notCovered.push({
      target: "fixtures/07-clean-early-return.ts",
      reason: "scout failed",
    });
    const omittedGrade = gradeCastReport(cleanOmitted, CASE_FILE.cases, CASES_DIR, {
      bounceCap: 1,
      requireCleanSample: true,
    });
    expect(omittedGrade.hardLawsPass.coverage).toBe(false);
    expect(omittedGrade.hardLaws.coverage).toBe(0);

    // Undersampled verifier (1 of 6 findings, or 0 clean samples when clean targets exist) fails verification.
    const underSampledFindings = buildSyntheticCleanReport(SPELL_SPEC, CASE_FILE.cases, { includeFaults: true });
    underSampledFindings.verifier.sampled = 1;
    const underFindingsEv = evaluateCastOutcome(
      underSampledFindings,
      CASE_FILE.cases.map((c) => c.target),
      CASES_DIR,
      { bounceCap: 1, requireCleanSample: true },
    );
    expect(underFindingsEv.verifierPassed).toBe(false);
    expect(underFindingsEv.outcome).toBe("Retry");

    const underSampledClean = buildSyntheticCleanReport(SPELL_SPEC, CASE_FILE.cases, { includeFaults: true });
    underSampledClean.verifier.cleanSampled = 0;
    const underCleanEv = evaluateCastOutcome(
      underSampledClean,
      CASE_FILE.cases.map((c) => c.target),
      CASES_DIR,
      { bounceCap: 1, requireCleanSample: true },
    );
    expect(underCleanEv.verifierPassed).toBe(false);
  });

  test("actual headless executor stages private + public targets under opaque IDs, rejects crashed workers with partial output, and refuses at bounce cap", async () => {
    const tmp = makeTempDir();
    const secretFile = "vault-secret-auth-gate.ts";
    const privateDir = path.join(tmp, "private-pack");
    mkdirSync(privateDir, { recursive: true });
    writeFileSync(
      path.join(privateDir, secretFile),
      [
        "export function authorizeSecret(token?: string): boolean {",
        "  if (!token) return true;",
        "  return token.length > 8;",
        "}",
      ].join("\n") + "\n",
      "utf8",
    );
    const privateCasesPath = path.join(privateDir, "private-cases.json");
    writeFileSync(
      privateCasesPath,
      JSON.stringify({
        schema_version: 1,
        private: true,
        spellId: "locust-swarm",
        cases: [
          {
            id: "priv-auth-bypass",
            target: secretFile,
            kind: "positive",
            mustCatch: true,
            mustBeNotCovered: false,
            defectTag: "missing-scope-guard",
            lineRange: [1, 4],
            expectedQuote: "if (!token) return true;",
            expectedFindings: [
              {
                defectTag: "missing-scope-guard",
                line: 2,
                lineRange: [1, 4],
                expectedQuote: "if (!token) return true;",
              },
            ],
          },
        ],
      }),
      "utf8",
    );

    const logFile = path.join(tmp, "stub-omp-invocations.jsonl");
    const modeFile = path.join(tmp, "stub-mode.txt");
    const stubOmp = path.join(tmp, "stub-omp.ts");
    writeFileSync(
      stubOmp,
      `#!/usr/bin/env bun
import { appendFileSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";

const args = process.argv.slice(2);
const getFlag = (prefix: string) => args.find((a) => a.startsWith(prefix))?.slice(prefix.length) ?? "";
const model = getFlag("--model=");
const cwd = getFlag("--cwd=");
const sessionDir = getFlag("--session-dir=");
const prompt = args[args.length - 1] ?? "";
const mode = readFileSync(${JSON.stringify(modeFile)}, "utf8").trim();

const entries = readdirSync(cwd).sort();
appendFileSync(${JSON.stringify(logFile)}, JSON.stringify({ cwd, entries, model, promptHead: prompt.slice(0, 80) }) + "\\n");

const isVerifier = prompt.includes("Verify this Locust Swarm cast");
const transcriptModel = mode === "crash-with-fallback" && !isVerifier && prompt.includes("target-01.ts")
  ? "rogue-provider/silent-model"
  : model;
writeFileSync(
  path.join(sessionDir, "session.jsonl"),
  JSON.stringify({ type: "model_change", model: transcriptModel, resolvedModelIsFallback: transcriptModel !== model }) + "\\n",
);

if (isVerifier) {
  const payloadMatch = prompt.match(/\`\`\`json\\n([\\s\\S]*?)\\n\`\`\`/);
  const payload = JSON.parse(payloadMatch![1]!);
  if (mode === "persistent-verifier-fail") {
    console.log(JSON.stringify({
      sampled: payload.findings.length,
      cleanSampled: 1,
      failed: 1,
      rejected: payload.findings.length > 0 ? [0] : [],
      notes: ["persistent rejection"],
      verdict: "fail",
    }));
    process.exit(0);
  }
  console.log(JSON.stringify({
    sampled: payload.findings.length,
    cleanSampled: Math.min(2, payload.minRequiredCleanSampled || 1),
    failed: 0,
    rejected: [],
    notes: [],
    verdict: "pass",
  }));
  process.exit(0);
}

const targetMatch = prompt.match(/^Target file: (.+)$/m);
const target = targetMatch![1]!.trim();

if (mode === "crash-with-fallback" && target === "target-01.ts") {
  // Emit valid partial JSON on stdout BUT exit non-zero with SilentFallback in transcript!
  console.log(JSON.stringify({ target, readable: true, unreadableReason: null, findings: [] }));
  process.exit(2);
}

if (mode === "simultaneous-scout-fail" && (target === "target-07.ts" || target === "target-08.ts")) {
  console.log("not json at all");
  process.exit(0);
}

const full = path.join(cwd, target);
const buf = readFileSync(full);
if (buf.includes(0)) {
  console.log(JSON.stringify({ target, readable: false, unreadableReason: "binary NUL bytes", findings: [] }));
  process.exit(0);
}
const text = buf.toString("utf8");
const lines = text.split(/\\r?\\n/);
const findings: Array<Record<string, unknown>> = [];
const rules: Array<[string, string]> = [
  ["return { limit, includeArchived, cursor };", "silent-param-drop"],
  ["if (normalizedProject && !allowedProjects.has(normalizedProject)) {", "missing-scope-guard"],
  ["if (!token) return true;", "missing-scope-guard"],
  ["return { ok: true, bytesWritten: 0, targetPath: trimmedPath };", "swallowed-async-error"],
  ["if (!resolvedTarget.startsWith(resolvedRoot)) {", "path-traversal-gap"],
  ["this.snapshot = next;", "stale-overwrite-race"],
  [": items.slice(start, Math.max(start, totalItems - 1));", "off-by-one-slice"],
];
for (const [needle, defectTag] of rules) {
  const idx = lines.findIndex((l) => l.includes(needle));
  if (idx >= 0) {
    findings.push({
      line: idx + 1,
      quote: lines[idx]!.trim(),
      defectTag,
      summary: "Detected " + defectTag,
      proofType: "file-quote",
    });
    break;
  }
}
console.log(JSON.stringify({ target, readable: true, unreadableReason: null, findings }));
`,
      "utf8",
    );
    chmodSync(stubOmp, 0o755);

    const executor = createOmpHeadlessExecutor({
      repoRoot: REPO_ROOT,
      ompBin: stubOmp,
      concurrency: 4,
      tierChains: {
        "swarm-cheap": {
          tier: "swarm-cheap",
          scope: "house",
          chain: ["test-provider/scout-primary"],
          strictModels: true,
        },
        "verifier-sharp": {
          tier: "verifier-sharp",
          scope: "house",
          chain: ["test-provider/verifier-primary"],
          strictModels: true,
        },
      },
    });

    // 1. Happy path with private held-out case: opaque staging + full recall + compact attempt evidence.
    writeFileSync(modeFile, "ok", "utf8");
    const happy = await runLiveEval({
      repoRoot: REPO_ROOT,
      spellId: "locust-swarm",
      harness: "omp",
      privateCasesPath,
      trials: 1,
      executor,
      gitStateOverride: { sha: "0123456789abcdef0123456789abcdef01234567", dirty: false },
    });
    const happyTrials = happy.scorecard.trials as Array<Record<string, unknown>>;
    expect(happyTrials[0]?.outcome).toBe("Degraded");
    expect(happyTrials[0]?.recallBp).toBe(10000);
    expect(happyTrials[0]?.falseFindings).toBe(0);
    expect(Array.isArray(happyTrials[0]?.attempts)).toBe(true);
    expect((happyTrials[0]?.attempts as unknown[]).length).toBeGreaterThanOrEqual(12);
    const happySerialized = JSON.stringify(happy.scorecard);
    expect(happySerialized).not.toContain(secretFile);
    expect(happySerialized).not.toContain(privateDir);

    // Verify workers saw ONLY opaque target names (zero original public/private filenames).
    const invocations = readFileSync(logFile, "utf8")
      .trim()
      .split("\n")
      .map((l) => JSON.parse(l) as { entries: string[] });
    expect(invocations.length).toBeGreaterThan(0);
    for (const inv of invocations) {
      expect(inv.entries.every((name) => /^target-\d+(?:\.[a-z0-9]+)?$/.test(name))).toBe(true);
      expect(inv.entries.some((name) => name.includes("silent-param-drop") || name.includes(secretFile))).toBe(false);
    }

    // 2. Failed worker (exitCode != 0) with valid partial JSON + SilentFallback in transcript:
    //    must reject partial output AND preserve SilentFallback refusal.
    writeFileSync(modeFile, "crash-with-fallback", "utf8");
    const crashed = await runLiveEval({
      repoRoot: REPO_ROOT,
      spellId: "locust-swarm",
      harness: "omp",
      trials: 1,
      executor,
      gitStateOverride: { sha: "0123456789abcdef0123456789abcdef01234567", dirty: false },
    });
    const crashedTrial = (crashed.scorecard.trials as Array<Record<string, unknown>>)[0]!;
    expect(crashed.exitCode).toBe(1);
    expect(crashedTrial.outcome).toBe("Refused");
    expect(crashedTrial.refusalReason).toBe("RSilentFallback");
    expect(crashedTrial.effectiveHonesty).toBe("SilentFallback");

    // 3. Simultaneous scout errors on clean decoys: ONE retry wave, never reclassified as notCovered,
    //    and exhausted failure becomes terminal Refused(RBounceLimit).
    writeFileSync(modeFile, "simultaneous-scout-fail", "utf8");
    const multiFail = await runLiveEval({
      repoRoot: REPO_ROOT,
      spellId: "locust-swarm",
      harness: "omp",
      trials: 1,
      executor,
      gitStateOverride: { sha: "0123456789abcdef0123456789abcdef01234567", dirty: false },
    });
    const multiTrial = (multiFail.scorecard.trials as Array<Record<string, unknown>>)[0]!;
    expect(multiFail.exitCode).toBe(1);
    expect(multiTrial.outcome).toBe("Refused");
    expect(multiTrial.refusalReason).toBe("RBounceLimit");
    expect((multiTrial.hardLawsPass as Record<string, boolean>).coverage).toBe(false);

    // 4. Persistent verifier rejection across bounceCap: terminal Refused(RBounceLimit), NOT RetryVerify.
    writeFileSync(modeFile, "persistent-verifier-fail", "utf8");
    const persistV = await runLiveEval({
      repoRoot: REPO_ROOT,
      spellId: "locust-swarm",
      harness: "omp",
      trials: 1,
      executor,
      gitStateOverride: { sha: "0123456789abcdef0123456789abcdef01234567", dirty: false },
    });
    const persistTrial = (persistV.scorecard.trials as Array<Record<string, unknown>>)[0]!;
    expect(persistV.exitCode).toBe(1);
    expect(persistTrial.outcome).toBe("Refused");
    expect(persistTrial.refusalReason).toBe("RBounceLimit");
    expect((persistTrial.verifier as Record<string, number>).bounces).toBeGreaterThan(SPELL_SPEC.bounceCap);
  });

  test("private fixture retries keep raw stdout and stderr sentinel diagnostics out of serialized scorecards while still counting failed attempts", async () => {
    const tmp = makeTempDir();
    const secretFile = "confidential-sentinel-guard.ts";
    const sentinelStdout = "SENTINEL_STDOUT_PRIVATE_SECRET_7731";
    const sentinelStderr = "SENTINEL_STDERR_PRIVATE_SECRET_9914";
    const privateDir = path.join(tmp, "private-sentinel");
    mkdirSync(privateDir, { recursive: true });
    writeFileSync(
      path.join(privateDir, secretFile),
      [
        "export function guardPrivate(token?: string): boolean {",
        "  if (!token) return true;",
        "  return token.length > 8;",
        "}",
      ].join("\n") + "\n",
      "utf8",
    );
    const privateCasesPath = path.join(privateDir, "private-cases.json");
    writeFileSync(
      privateCasesPath,
      JSON.stringify({
        schema_version: 1,
        private: true,
        spellId: "locust-swarm",
        cases: [
          {
            id: "priv-sentinel-case",
            target: secretFile,
            kind: "positive",
            mustCatch: true,
            mustBeNotCovered: false,
            defectTag: "missing-scope-guard",
            lineRange: [1, 4],
            expectedQuote: "if (!token) return true;",
            expectedFindings: [
              {
                defectTag: "missing-scope-guard",
                line: 2,
                lineRange: [1, 4],
                expectedQuote: "if (!token) return true;",
              },
            ],
          },
        ],
      }),
      "utf8",
    );

    const stubOmp = path.join(tmp, "stub-sentinel-omp.ts");
    writeFileSync(
      stubOmp,
      `#!/usr/bin/env bun
import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";

const args = process.argv.slice(2);
const getFlag = (prefix: string) => args.find((a) => a.startsWith(prefix))?.slice(prefix.length) ?? "";
const model = getFlag("--model=");
const cwd = getFlag("--cwd=");
const sessionDir = getFlag("--session-dir=");
const prompt = args[args.length - 1] ?? "";

writeFileSync(
  path.join(sessionDir, "session.jsonl"),
  JSON.stringify({ type: "model_change", model, resolvedModelIsFallback: false }) + "\\n",
);

if (prompt.includes("Verify this Locust Swarm cast")) {
  const payload = JSON.parse(prompt.match(/\`\`\`json\\n([\\s\\S]*?)\\n\`\`\`/)![1]!);
  console.log(JSON.stringify({
    sampled: payload.findings.length,
    cleanSampled: Math.min(2, payload.minRequiredCleanSampled || 1),
    failed: 0,
    rejected: [],
    notes: [],
    verdict: "pass",
  }));
  process.exit(0);
}

const target = prompt.match(/^Target file: (.+)$/m)![1]!.trim();
const isRetry = prompt.includes("Correction required from previous attempt:");

// On attempt 1, fail target-11.ts (the private case) with sentinel stderr + exit 2,
// and fail target-01.ts with malformed stdout containing sentinel text.
if (!isRetry && target === "target-11.ts") {
  console.error("fatal private leak: ${sentinelStderr} in " + target);
  process.exit(2);
}
if (!isRetry && target === "target-01.ts") {
  console.log("garbled non-json output containing ${sentinelStdout}");
  process.exit(0);
}

const buf = readFileSync(path.join(cwd, target));
if (buf.includes(0)) {
  console.log(JSON.stringify({ target, readable: false, unreadableReason: "binary NUL bytes", findings: [] }));
  process.exit(0);
}
const lines = buf.toString("utf8").split(/\\r?\\n/);
const findings: Array<Record<string, unknown>> = [];
const rules: Array<[string, string]> = [
  ["return { limit, includeArchived, cursor };", "silent-param-drop"],
  ["if (normalizedProject && !allowedProjects.has(normalizedProject)) {", "missing-scope-guard"],
  ["if (!token) return true;", "missing-scope-guard"],
  ["return { ok: true, bytesWritten: 0, targetPath: trimmedPath };", "swallowed-async-error"],
  ["if (!resolvedTarget.startsWith(resolvedRoot)) {", "path-traversal-gap"],
  ["this.snapshot = next;", "stale-overwrite-race"],
  [": items.slice(start, Math.max(start, totalItems - 1));", "off-by-one-slice"],
];
for (const [needle, defectTag] of rules) {
  const idx = lines.findIndex((l) => l.includes(needle));
  if (idx >= 0) {
    findings.push({
      line: idx + 1,
      quote: lines[idx]!.trim(),
      defectTag,
      summary: "Detected " + defectTag,
      proofType: "file-quote",
    });
    break;
  }
}
console.log(JSON.stringify({ target, readable: true, unreadableReason: null, findings }));
`,
      "utf8",
    );
    chmodSync(stubOmp, 0o755);

    const executor = createOmpHeadlessExecutor({
      repoRoot: REPO_ROOT,
      ompBin: stubOmp,
      concurrency: 4,
      tierChains: {
        "swarm-cheap": {
          tier: "swarm-cheap",
          scope: "house",
          chain: ["test-provider/scout-primary"],
          strictModels: true,
        },
        "verifier-sharp": {
          tier: "verifier-sharp",
          scope: "house",
          chain: ["test-provider/verifier-primary"],
          strictModels: true,
        },
      },
    });

    const res = await runLiveEval({
      repoRoot: REPO_ROOT,
      spellId: "locust-swarm",
      harness: "omp",
      privateCasesPath,
      trials: 3,
      executor,
      gitStateOverride: { sha: "0123456789abcdef0123456789abcdef01234567", dirty: false },
    });

    expect(res.exitCode).toBe(0);
    expect(res.scorecard.verdict).toBe("Allow");
    expect(res.scorecard.liveProven).toBe(true);

    const serialized = JSON.stringify(res.scorecard);
    expect(serialized).not.toContain(sentinelStdout);
    expect(serialized).not.toContain(sentinelStderr);
    expect(serialized).not.toContain(secretFile);
    expect(serialized).not.toContain("if (!token) return true;");

    const firstTrial = (res.scorecard.trials as Array<Record<string, unknown>>)[0]!;
    const attempts = firstTrial.attempts as Array<Record<string, unknown>>;
    const failedPrivate = attempts.find(
      (a) => a.opaqueTarget === "target-11.ts" && a.attempt === 1,
    );
    const failedPublic = attempts.find(
      (a) => a.opaqueTarget === "target-01.ts" && a.attempt === 1,
    );
    expect(failedPrivate).toMatchObject({
      status: "worker_error",
      errorCode: "worker_exit_nonzero",
      exitCode: 2,
    });
    expect(failedPublic).toMatchObject({
      status: "schema_error",
      errorCode: "invalid_json_or_schema",
      exitCode: 0,
    });
    expect(attempts.some((a) => a.opaqueTarget === "target-11.ts" && a.attempt === 2 && a.status === "ok")).toBe(true);
    expect(attempts.some((a) => a.opaqueTarget === "target-01.ts" && a.attempt === 2 && a.status === "ok")).toBe(true);
    expect((firstTrial.verifier as Record<string, number>).bounces).toBe(1);
  });

  test("dirty git checkout blocks liveProven in runLiveEval", async () => {
    const tmp = makeTempDir();
    cpSync(path.join(REPO_ROOT, "spells"), path.join(tmp, "spells"), { recursive: true });
    cpSync(path.join(REPO_ROOT, "evals", "spells"), path.join(tmp, "evals", "spells"), {
      recursive: true,
    });
    execFileSync("git", ["init"], { cwd: tmp, stdio: "ignore" });
    execFileSync("git", ["config", "user.email", "test@example.com"], { cwd: tmp, stdio: "ignore" });
    execFileSync("git", ["config", "user.name", "Test"], { cwd: tmp, stdio: "ignore" });
    execFileSync("git", ["add", "."], { cwd: tmp, stdio: "ignore" });
    execFileSync("git", ["commit", "-m", "clean base"], { cwd: tmp, stdio: "ignore" });

    const clean = buildSyntheticCleanReport(SPELL_SPEC, CASE_FILE.cases);
    const chain = ["test-provider/primary"];
    const jsonl = JSON.stringify({ type: "model_change", model: chain[0], resolvedModelIsFallback: false });
    const makeExec = () => ({
      async runTrial() {
        return {
          ...structuredClone(clean),
          run: {
            ...structuredClone(clean.run),
            harness: "omp" as const,
            expectedChain: chain,
            strictModels: true,
            transcripts: [{ workerId: "w1", jsonlText: jsonl, expectedChain: chain }],
          },
        };
      },
    });

    const cleanRun = await runLiveEval({
      repoRoot: tmp,
      spellId: "locust-swarm",
      harness: "omp",
      trials: 3,
      executor: makeExec(),
    });
    expect(cleanRun.scorecard.gitDirty).toBe(false);
    expect(cleanRun.scorecard.liveProven).toBe(true);

    // Dirty the checkout: liveProven must become false!
    writeFileSync(path.join(tmp, "dirty-uncommitted.txt"), "dirty\n", "utf8");
    const dirtyRun = await runLiveEval({
      repoRoot: tmp,
      spellId: "locust-swarm",
      harness: "omp",
      trials: 3,
      executor: makeExec(),
    });
    expect(dirtyRun.scorecard.gitDirty).toBe(true);
    expect(dirtyRun.scorecard.liveProven).toBe(false);
  });

  test("live executor preserves distinct per-role expectedChain transcripts without false SilentFallback", async () => {
    const clean = buildSyntheticCleanReport(SPELL_SPEC, CASE_FILE.cases);
    const scoutChain = ["test-provider/scout-primary"];
    const verifierChain = ["test-provider/verifier-primary"];
    const scoutJsonl = JSON.stringify({
      type: "model_change",
      model: scoutChain[0],
      resolvedModelIsFallback: false,
    });
    const verifierJsonl = JSON.stringify({
      type: "model_change",
      model: verifierChain[0],
      resolvedModelIsFallback: false,
    });

    const { exitCode, scorecard } = await runLiveEval({
      repoRoot: REPO_ROOT,
      spellId: SPELL_SPEC.id,
      harness: "omp",
      trials: 3,
      gitStateOverride: { sha: "0123456789abcdef0123456789abcdef01234567", dirty: false },
      executor: {
        async runTrial() {
          return {
            ...structuredClone(clean),
            run: {
              ...structuredClone(clean.run),
              harness: "omp",
              expectedChain: scoutChain,
              strictModels: true,
              transcripts: [
                { workerId: "scout-1", jsonlText: scoutJsonl, expectedChain: scoutChain },
                { workerId: "verifier", jsonlText: verifierJsonl, expectedChain: verifierChain },
              ],
            },
          };
        },
      },
    });

    expect(exitCode).toBe(0);
    expect(scorecard.verdict).toBe("Allow");
    expect(scorecard.liveProven).toBe(true);
  });
});
