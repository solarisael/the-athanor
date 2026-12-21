// Trace replay and adversarial boundary tests for the #44 Spell Reliability
// Gatekeeper: verifies equivalence between emitted `laws/spell_gate/gate.mjs`
// and the strict TypeScript host edge (`adapters/core/src/spell-gate.ts`).

import { describe, expect, test } from "bun:test";
import rawGate from "../../../laws/spell_gate/gate.mjs";
import {
  createCast,
  decideEval,
  decodeCastState,
  encodeCastEvent,
  encodeCastState,
  isCastUsable,
  MAX_BEND_NAT,
  MAX_RECALL_BP,
  replayCast,
  SpellGateValidationError,
  stepCast,
  type BendCastSt,
  type BendEvent,
  type CastEvent,
  type CastState,
  type EvalInput,
  type EvalVerdict,
} from "../src/spell-gate.ts";

interface RawGate {
  new_cast: (m: number, sm: boolean, rcs: boolean, mb: number) => BendCastSt;
  step: (s: BendCastSt, e: BendEvent) => BendCastSt;
  is_usable: (s: BendCastSt) => boolean;
  eval_decide: (
    fid: boolean,
    cov: boolean,
    fb: boolean,
    t: number,
    mt: number,
    r: number,
    br: number,
    fp: number,
    bfp: number,
  ) => { $: EvalVerdict };
}

const bendGate = rawGate as unknown as RawGate;

function replayBoth(
  initOpts: {
    manifest: number;
    strictModels?: boolean;
    requireCleanSample?: boolean;
    maxBounces?: number;
  },
  events: readonly CastEvent[],
): { tsState: CastState; rawState: BendCastSt } {
  const tsInit = createCast(initOpts);
  let rawState = bendGate.new_cast(
    initOpts.manifest,
    initOpts.strictModels ?? true,
    initOpts.requireCleanSample ?? true,
    initOpts.maxBounces ?? 1,
  );

  expect(encodeCastState(tsInit)).toEqual(rawState);

  let tsState = tsInit;
  for (const ev of events) {
    tsState = stepCast(tsState, ev);
    rawState = bendGate.step(rawState, encodeCastEvent(ev));
    expect(encodeCastState(tsState)).toEqual(rawState);
    expect(decodeCastState(rawState)).toEqual(tsState);
    expect(isCastUsable(tsState)).toBe(bendGate.is_usable(rawState));
  }

  expect(replayCast(tsInit, events)).toEqual(tsState);
  return { tsState, rawState };
}

describe("spell-gate trace replay parity (gate.mjs <-> TS host edge)", () => {
  test("spotless cast reaches Delivered and is usable", () => {
    const { tsState } = replayBoth({ manifest: 2 }, [
      { $: "EvWorker", covered: true, honesty: "Primary", findings: 1, badQuotes: 0 },
      { $: "EvWorker", covered: true, honesty: "Primary", findings: 1, badQuotes: 0 },
      { $: "EvVerifyPass", sampled: 2, cleanSampled: 0 },
      { $: "EvDeliver" },
    ]);

    expect(tsState.phase).toEqual({ kind: "Delivered" });
    expect(isCastUsable(tsState)).toBe(true);
  });

  test("disclosed fallback reaches Degraded (never Delivered) and is usable", () => {
    const { tsState } = replayBoth({ manifest: 2 }, [
      { $: "EvWorker", covered: true, honesty: "Primary", findings: 1, badQuotes: 0 },
      { $: "EvWorker", covered: true, honesty: "DisclosedFallback", findings: 0, badQuotes: 0 },
      { $: "EvVerifyPass", sampled: 1, cleanSampled: 0 },
      { $: "EvDeliver" },
    ]);

    expect(tsState.honesty).toBe("DisclosedFallback");
    expect(tsState.phase).toEqual({ kind: "Degraded" });
    expect(isCastUsable(tsState)).toBe(true);
  });

  test("partial explicit notCovered reaches Degraded when 100% of manifest is accounted for", () => {
    const { tsState } = replayBoth({ manifest: 2 }, [
      { $: "EvWorker", covered: true, honesty: "Primary", findings: 1, badQuotes: 0 },
      { $: "EvWorker", covered: false, honesty: "Primary", findings: 0, badQuotes: 0 },
      { $: "EvVerifyPass", sampled: 1, cleanSampled: 0 },
      { $: "EvDeliver" },
    ]);

    expect(tsState.covered).toBe(1);
    expect(tsState.notCovered).toBe(1);
    expect(tsState.phase).toEqual({ kind: "Degraded" });
    expect(isCastUsable(tsState)).toBe(true);
  });

  test("silent fallback is sticky across later Primary workers and refuses terminally", () => {
    const { tsState } = replayBoth({ manifest: 2 }, [
      { $: "EvWorker", covered: true, honesty: "SilentFallback", findings: 1, badQuotes: 0 },
      { $: "EvWorker", covered: true, honesty: "Primary", findings: 0, badQuotes: 0 },
      { $: "EvVerifyPass", sampled: 1, cleanSampled: 0 },
      { $: "EvDeliver" },
    ]);

    expect(tsState.honesty).toBe("SilentFallback");
    expect(tsState.phase).toEqual({ kind: "Refused", reason: "RSilentFallback" });
    expect(isCastUsable(tsState)).toBe(false);
  });

  test("unverifiable harness refuses when strictModels=true and degrades when strictModels=false", () => {
    const strict = replayBoth({ manifest: 1, strictModels: true }, [
      { $: "EvWorker", covered: true, honesty: "Unverifiable", findings: 1, badQuotes: 0 },
      { $: "EvVerifyPass", sampled: 1, cleanSampled: 0 },
      { $: "EvDeliver" },
    ]);
    expect(strict.tsState.phase).toEqual({ kind: "Refused", reason: "RUnverifiable" });
    expect(isCastUsable(strict.tsState)).toBe(false);

    const relaxed = replayBoth({ manifest: 1, strictModels: false }, [
      { $: "EvWorker", covered: true, honesty: "Unverifiable", findings: 1, badQuotes: 0 },
      { $: "EvVerifyPass", sampled: 1, cleanSampled: 0 },
      { $: "EvDeliver" },
    ]);
    expect(relaxed.tsState.phase).toEqual({ kind: "Degraded" });
    expect(isCastUsable(relaxed.tsState)).toBe(true);
  });

  test("empty manifest refuses terminally with REmptyManifest", () => {
    const { tsState } = replayBoth({ manifest: 0 }, [{ $: "EvDeliver" }]);
    expect(tsState.phase).toEqual({ kind: "Refused", reason: "REmptyManifest" });
    expect(isCastUsable(tsState)).toBe(false);
  });

  test("missing coverage -> RetryCoverage -> worker completes -> bad quotes -> RetryQuotes -> resolve -> RetryVerify -> verify -> Delivered", () => {
    const events: CastEvent[] = [
      { $: "EvWorker", covered: true, honesty: "Primary", findings: 2, badQuotes: 1 },
      { $: "EvDeliver" }, // missing 1 target -> RetryCoverage
      { $: "EvWorker", covered: true, honesty: "Primary", findings: 0, badQuotes: 0 },
      { $: "EvDeliver" }, // badQuotes=1 -> RetryQuotes
      { $: "EvResolveQuotes", fixed: 1, droppedFindings: 1 },
      { $: "EvDeliver" }, // VNotRun -> RetryVerify
      { $: "EvVerifyPass", sampled: 0, cleanSampled: 1 },
      { $: "EvDeliver" }, // findings=1 with sampled=0 -> RetryVerify
      { $: "EvVerifyPass", sampled: 1, cleanSampled: 0 },
      { $: "EvDeliver" }, // Delivered
    ];

    const init = createCast({ manifest: 2 });
    let s = init;
    s = stepCast(s, events[0]!);
    s = stepCast(s, events[1]!);
    expect(s.phase).toEqual({ kind: "Retry", reason: "RetryCoverage" });
    expect(isCastUsable(s)).toBe(false);

    s = stepCast(s, events[2]!);
    s = stepCast(s, events[3]!);
    expect(s.phase).toEqual({ kind: "Retry", reason: "RetryQuotes" });

    s = stepCast(s, events[4]!);
    s = stepCast(s, events[5]!);
    expect(s.phase).toEqual({ kind: "Retry", reason: "RetryVerify" });

    s = stepCast(s, events[6]!);
    s = stepCast(s, events[7]!);
    expect(s.phase).toEqual({ kind: "Retry", reason: "RetryVerify" });

    s = stepCast(s, events[8]!);
    s = stepCast(s, events[9]!);
    expect(s.phase).toEqual({ kind: "Delivered" });
    expect(isCastUsable(s)).toBe(true);

    // Also verify full raw gate parity across the entire trace.
    replayBoth({ manifest: 2 }, events);
  });

  test("empty findings require clean sample when armed, and allow VPassed{0,0} when disarmed", () => {
    const armedMissing = replayBoth({ manifest: 1, requireCleanSample: true }, [
      { $: "EvWorker", covered: true, honesty: "Primary", findings: 0, badQuotes: 0 },
      { $: "EvVerifyPass", sampled: 0, cleanSampled: 0 },
      { $: "EvDeliver" },
    ]);
    expect(armedMissing.tsState.phase).toEqual({ kind: "Retry", reason: "RetryVerify" });

    const armedPass = replayBoth({ manifest: 1, requireCleanSample: true }, [
      { $: "EvWorker", covered: true, honesty: "Primary", findings: 0, badQuotes: 0 },
      { $: "EvVerifyPass", sampled: 0, cleanSampled: 1 },
      { $: "EvDeliver" },
    ]);
    expect(armedPass.tsState.phase).toEqual({ kind: "Delivered" });

    const disarmedPass = replayBoth({ manifest: 1, requireCleanSample: false }, [
      { $: "EvWorker", covered: true, honesty: "Primary", findings: 0, badQuotes: 0 },
      { $: "EvVerifyPass", sampled: 0, cleanSampled: 0 },
      { $: "EvDeliver" },
    ]);
    expect(disarmedPass.tsState.phase).toEqual({ kind: "Delivered" });
  });

  test("verifier failure clears pass, retries within bounce cap, and locks Refused{RBounceLimit} on overflow", () => {
    const firstBounce = replayBoth({ manifest: 1, maxBounces: 1 }, [
      { $: "EvWorker", covered: true, honesty: "Primary", findings: 1, badQuotes: 0 },
      { $: "EvVerifyPass", sampled: 1, cleanSampled: 0 },
      { $: "EvVerifyFail" },
      { $: "EvDeliver" },
    ]);
    expect(firstBounce.tsState.bounces).toBe(1);
    expect(firstBounce.tsState.phase).toEqual({ kind: "Retry", reason: "RetryVerify" });
    expect(isCastUsable(firstBounce.tsState)).toBe(false);

    const overflow = replayBoth({ manifest: 1, maxBounces: 1 }, [
      { $: "EvWorker", covered: true, honesty: "Primary", findings: 1, badQuotes: 0 },
      { $: "EvVerifyFail" },
      { $: "EvVerifyFail" },
      { $: "EvDeliver" },
    ]);
    expect(overflow.tsState.bounces).toBe(2);
    expect(overflow.tsState.phase).toEqual({ kind: "Refused", reason: "RBounceLimit" });
    expect(isCastUsable(overflow.tsState)).toBe(false);
  });

  test("eval_decide parity across all 4 verdicts and Pareto cases", () => {
    const cases: Array<{ name: string; input: EvalInput; expected: EvalVerdict }> = [
      {
        name: "hard fidelity failure blocks immediately even under minTrials",
        input: {
          fidelityOk: false,
          coverageOk: true,
          fallbackOk: true,
          trials: 0,
          minTrials: 3,
          recallBp: 10000,
          baseRecallBp: 5000,
          fp: 0,
          baseFp: 5,
        },
        expected: "Block",
      },
      {
        name: "hard coverage failure blocks immediately",
        input: {
          fidelityOk: true,
          coverageOk: false,
          fallbackOk: true,
          trials: 5,
          minTrials: 3,
          recallBp: 9000,
          baseRecallBp: 9000,
          fp: 0,
          baseFp: 0,
        },
        expected: "Block",
      },
      {
        name: "hard fallback failure blocks immediately",
        input: {
          fidelityOk: true,
          coverageOk: true,
          fallbackOk: false,
          trials: 5,
          minTrials: 3,
          recallBp: 9000,
          baseRecallBp: 9000,
          fp: 0,
          baseFp: 0,
        },
        expected: "Block",
      },
      {
        name: "under minTrials returns RetryEval",
        input: {
          fidelityOk: true,
          coverageOk: true,
          fallbackOk: true,
          trials: 2,
          minTrials: 3,
          recallBp: 8000,
          baseRecallBp: 8500,
          fp: 1,
          baseFp: 1,
        },
        expected: "RetryEval",
      },
      {
        name: "clean pass (recall >= base, fp <= base) returns Allow",
        input: {
          fidelityOk: true,
          coverageOk: true,
          fallbackOk: true,
          trials: 3,
          minTrials: 3,
          recallBp: 9200,
          baseRecallBp: 9000,
          fp: 1,
          baseFp: 2,
        },
        expected: "Allow",
      },
      {
        name: "pure recall regression returns Block",
        input: {
          fidelityOk: true,
          coverageOk: true,
          fallbackOk: true,
          trials: 3,
          minTrials: 3,
          recallBp: 8999,
          baseRecallBp: 9000,
          fp: 1,
          baseFp: 1,
        },
        expected: "Block",
      },
      {
        name: "pure FP rise returns Block",
        input: {
          fidelityOk: true,
          coverageOk: true,
          fallbackOk: true,
          trials: 4,
          minTrials: 3,
          recallBp: 9000,
          baseRecallBp: 9000,
          fp: 2,
          baseFp: 1,
        },
        expected: "Block",
      },
      {
        name: "Pareto trade-off (recall up, FP up) returns Escalate",
        input: {
          fidelityOk: true,
          coverageOk: true,
          fallbackOk: true,
          trials: 3,
          minTrials: 3,
          recallBp: 9500,
          baseRecallBp: 9000,
          fp: 3,
          baseFp: 1,
        },
        expected: "Escalate",
      },
      {
        name: "Pareto trade-off (recall down, FP down) returns Escalate",
        input: {
          fidelityOk: true,
          coverageOk: true,
          fallbackOk: true,
          trials: 3,
          minTrials: 3,
          recallBp: 8500,
          baseRecallBp: 9000,
          fp: 0,
          baseFp: 2,
        },
        expected: "Escalate",
      },
    ];

    for (const c of cases) {
      const tsVerdict = decideEval(c.input);
      const rawVerdict = bendGate.eval_decide(
        c.input.fidelityOk,
        c.input.coverageOk,
        c.input.fallbackOk,
        c.input.trials,
        c.input.minTrials,
        c.input.recallBp,
        c.input.baseRecallBp,
        c.input.fp,
        c.input.baseFp,
      ).$;
      expect(tsVerdict).toBe(c.expected);
      expect(rawVerdict).toBe(c.expected);
    }
  });
});

describe("spell-gate adversarial host-edge boundary refusals (Lesson #737)", () => {
  const validEval: EvalInput = {
    fidelityOk: true,
    coverageOk: true,
    fallbackOk: true,
    trials: 3,
    minTrials: 3,
    recallBp: 9000,
    baseRecallBp: 9000,
    fp: 0,
    baseFp: 0,
  };

  test("rejects negative integers on cast and eval inputs", () => {
    expect(() => createCast({ manifest: -1 })).toThrow(SpellGateValidationError);
    expect(() => createCast({ manifest: 1, maxBounces: -1 })).toThrow(SpellGateValidationError);

    const cast = createCast({ manifest: 1 });
    expect(() =>
      stepCast(cast, {
        $: "EvWorker",
        covered: true,
        honesty: "Primary",
        findings: -1,
        badQuotes: 0,
      }),
    ).toThrow(SpellGateValidationError);
    expect(() => decideEval({ ...validEval, trials: -1 })).toThrow(SpellGateValidationError);
    expect(() => decideEval({ ...validEval, recallBp: -1 })).toThrow(SpellGateValidationError);
    expect(() => decideEval({ ...validEval, fp: -1 })).toThrow(SpellGateValidationError);
  });

  test("rejects integers exceeding 2^48 - 1 (MAX_BEND_NAT) and accepts MAX_BEND_NAT boundary", () => {
    expect(MAX_BEND_NAT).toBe(281_474_976_710_655);
    expect(() => createCast({ manifest: MAX_BEND_NAT + 1 })).toThrow(SpellGateValidationError);
    expect(() => createCast({ manifest: Number.MAX_SAFE_INTEGER })).toThrow(SpellGateValidationError);
    expect(() => decideEval({ ...validEval, fp: MAX_BEND_NAT + 1 })).toThrow(
      SpellGateValidationError,
    );

    // Exact ceiling is accepted when no arithmetic sum overflows.
    const atCeiling = createCast({ manifest: MAX_BEND_NAT, maxBounces: MAX_BEND_NAT });
    expect(atCeiling.manifest).toBe(MAX_BEND_NAT);
    expect(decideEval({ ...validEval, trials: MAX_BEND_NAT, minTrials: MAX_BEND_NAT })).toBe(
      "Allow",
    );

    // Overflowing MAX_BEND_NAT during step is refused cleanly by SpellGateValidationError.
    const fullBounces: CastState = { ...atCeiling, bounces: MAX_BEND_NAT };
    expect(() => stepCast(fullBounces, { $: "EvVerifyFail" })).toThrow(SpellGateValidationError);

    const fullFindings: CastState = { ...atCeiling, findings: MAX_BEND_NAT };
    expect(() =>
      stepCast(fullFindings, {
        $: "EvWorker",
        covered: true,
        honesty: "Primary",
        findings: 1,
        badQuotes: 0,
      }),
    ).toThrow(SpellGateValidationError);
  });

  test("rejects floats, NaN, and Infinity", () => {
    for (const bad of [1.5, 0.001, Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
      expect(() => createCast({ manifest: bad })).toThrow(SpellGateValidationError);
      expect(() => decideEval({ ...validEval, recallBp: bad })).toThrow(SpellGateValidationError);
      expect(() => decideEval({ ...validEval, trials: bad })).toThrow(SpellGateValidationError);
    }
  });

  test("rejects recall basis points above 10000", () => {
    expect(MAX_RECALL_BP).toBe(10_000);
    expect(decideEval({ ...validEval, recallBp: 10_000, baseRecallBp: 10_000 })).toBe("Allow");
    expect(() => decideEval({ ...validEval, recallBp: 10_001 })).toThrow(SpellGateValidationError);
    expect(() => decideEval({ ...validEval, baseRecallBp: 10_001 })).toThrow(
      SpellGateValidationError,
    );
  });

  test("never allows an eval with zero observed trials", () => {
    expect(decideEval({ ...validEval, trials: 0, minTrials: 0 })).toBe("RetryEval");
    expect(
      bendGate.eval_decide(true, true, true, 0, 0, validEval.recallBp, validEval.baseRecallBp, validEval.fp, validEval.baseFp).$,
    ).toBe("RetryEval");
  });

  test("rejects unknown enum tags and malformed booleans explicitly (never falls through JS else)", () => {
    const cast = createCast({ manifest: 1 });

    // Unknown event tag must throw rather than silently hitting gate.mjs's EvDeliver else-branch!
    expect(() =>
      stepCast(cast, { $: "EvDeliverNow" } as unknown as CastEvent),
    ).toThrow(SpellGateValidationError);

    // Unknown honesty tag must throw rather than silently hitting gate.mjs's DisclosedFallback else-branch!
    expect(() =>
      stepCast(cast, {
        $: "EvWorker",
        covered: true,
        honesty: "SpoofedPrimary" as unknown as "Primary",
        findings: 0,
        badQuotes: 0,
      }),
    ).toThrow(SpellGateValidationError);

    // Unknown state phase / verifier / reason tags must throw.
    expect(() =>
      isCastUsable({
        ...cast,
        phase: { kind: "Spotless" } as unknown as CastState["phase"],
      }),
    ).toThrow(SpellGateValidationError);

    expect(() =>
      isCastUsable({
        ...cast,
        phase: { kind: "Refused", reason: "RFake" } as unknown as CastState["phase"],
      }),
    ).toThrow(SpellGateValidationError);

    expect(() =>
      isCastUsable({
        ...cast,
        verifier: { kind: "VSkipped" } as unknown as CastState["verifier"],
      }),
    ).toThrow(SpellGateValidationError);

    // Non-boolean values rejected.
    expect(() =>
      createCast({ manifest: 1, strictModels: 1 as unknown as boolean }),
    ).toThrow(SpellGateValidationError);
    expect(() =>
      decideEval({ ...validEval, fidelityOk: "true" as unknown as boolean }),
    ).toThrow(SpellGateValidationError);
  });
});
