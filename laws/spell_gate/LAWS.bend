# Laws for the #44 Spell Reliability Gatekeeper (4-way contract).
# Open claims; the proofs live in PROOF.bend.
# Operator-owned boundary (Lesson #494): application code and PROOF.bend may
# change freely; these laws never weaken merely because a proof gets hard.
#
# Cast outcomes (4-way):
#   Delivered{}   - spotless pass (0 not_covered, Primary model, 0 bad quotes, verified)
#   Degraded{}    - usable scarred pass (all accounted for, 0 bad quotes, verified,
#                   but not_covered > 0 or DisclosedFallback or non-strict Unverifiable)
#   Retry{r}      - recoverable gap within bounce budget (never counts as usable)
#   Refused{r}    - terminal integrity breach, empty manifest, or bounce overflow
#
# Eval verdicts (4-way):
#   Allow{}       - hard invariants 100%, trials >= min_trials, recall >= base, fp <= base
#   RetryEval{}   - hard invariants 100%, borderline recall/fp, trials < min_trials
#   Escalate{}    - hard invariants 100%, trials >= min_trials, Pareto trade-off for operator
#   Block{}       - any hard invariant fails (immediate) or pure regression at trials >= min_trials

import Base
import ./spell_gate.bend as G

# --- Layer 1: Model & Fallback Honesty ---

# Once any worker falls back silently, later clean Primary workers never erase it.
law silent_fallback_is_sticky:
  for s: G.CastSt
  for cov: Bool
  for f: Nat
  for bq: Nat
  {G.honesty(G.step(G.with_honesty(s, G.SilentFallback{}), G.EvWorker{cov, G.Primary{}, f, bq})) == G.SilentFallback{} : G.ModelHonesty}

# A cast tainted by a silent fallback refuses terminally (never Delivered, Degraded, or Retry).
law silent_fallback_refuses:
  for s: G.CastSt
  {G.phase(G.step(G.with_honesty(s, G.SilentFallback{}), G.EvDeliver{})) == G.Refused{G.RSilentFallback{}} : G.Phase}

# Strict model pinning refuses an unverifiable harness terminally.
law strict_unverifiable_refuses:
  for s: G.CastSt
  {G.phase(G.step(G.with_strict_honesty(s, True{}, G.Unverifiable{}), G.EvDeliver{})) == G.Refused{G.RUnverifiable{}} : G.Phase}

# --- Layer 3: Empty Manifest, Coverage, Quotes, Verifier & Bounce Cap ---

# An empty manifest (0 targets) refuses terminally so a vacuous cast cannot pass.
law empty_manifest_refuses:
  for s: G.CastSt
  {G.phase(G.step(G.with_empty_manifest(s), G.EvDeliver{})) == G.Refused{G.REmptyManifest{}} : G.Phase}

# Missing manifest coverage within bounce budget returns RetryCoverage (never Delivered or Degraded).
law missing_coverage_retries:
  for +cov: Nat
  for +nc: Nat
  for +gap: Nat
  for s: G.CastSt
  {G.phase(G.step(G.with_missing_coverage(s, (1n + gap + cov + nc : Nat), cov, nc), G.EvDeliver{})) == G.Retry{G.RetryCoverage{}} : G.Phase}

# Unverified mechanical proofs (bad quotes/commands) within budget return RetryQuotes.
law unverified_quote_retries:
  for q: Nat
  for s: G.CastSt
  {G.phase(G.step(G.with_bad_quotes_ready(s, (1n + q : Nat)), G.EvDeliver{})) == G.Retry{G.RetryQuotes{}} : G.Phase}

# Non-empty findings without a sampled verifier return RetryVerify (never Delivered or Degraded).
law findings_without_sample_retries:
  for f: Nat
  for cs: Nat
  for s: G.CastSt
  {G.phase(G.step(G.with_findings_unverified(s, (1n + f : Nat), G.VPassed{0n, cs}), G.EvDeliver{})) == G.Retry{G.RetryVerify{}} : G.Phase}

law findings_not_run_retries:
  for f: Nat
  for s: G.CastSt
  {G.phase(G.step(G.with_findings_unverified(s, (1n + f : Nat), G.VNotRun{}), G.EvDeliver{})) == G.Retry{G.RetryVerify{}} : G.Phase}

# Empty findings with clean-sample check armed and 0 clean samples return RetryVerify.
law empty_findings_missing_clean_sample_retries:
  for fs: Nat
  for s: G.CastSt
  {G.phase(G.step(G.with_empty_missing_clean(s, G.VPassed{fs, 0n}), G.EvDeliver{})) == G.Retry{G.RetryVerify{}} : G.Phase}

# A failed verifier sample clears prior pass state so immediate delivery is never usable.
law bounce_blocks_immediate_delivery:
  for s: G.CastSt
  {G.is_usable(G.step(G.step(s, G.EvVerifyFail{}), G.EvDeliver{})) == False{} : Bool}

# Exceeding max_bounces locks RefusedBounceLimit terminally (no infinite retry loop).
law bounce_overflow_locks_refused:
  for +mb: Nat
  for s: G.CastSt
  {G.phase(G.step(G.step(G.with_clean_bounces(s, mb, mb), G.EvVerifyFail{}), G.EvDeliver{})) == G.Refused{G.RBounceLimit{}} : G.Phase}

# --- Spotless Delivered vs Honest Degraded Separation ---

# A spotless cast (0 not_covered, Primary, 0 bad quotes, verified) reaches Delivered.
law spotless_cast_delivers:
  for +n: Nat
  for +f: Nat
  {G.phase(G.step(G.spotless_ready_cast((1n + n : Nat), (1n + f : Nat)), G.EvDeliver{})) == G.Delivered{} : G.Phase}

# A disclosed fallback can never claim spotless Delivered; it reaches Degraded.
law disclosed_fallback_degrades:
  for +n: Nat
  for +f: Nat
  {G.phase(G.step(G.fallback_ready_cast((1n + n : Nat), (1n + f : Nat)), G.EvDeliver{})) == G.Degraded{} : G.Phase}

# Any explicit not_covered target prevents spotless Delivered; it reaches Degraded.
law partial_coverage_degrades:
  for +cov: Nat
  for +nc: Nat
  for +f: Nat
  {G.phase(G.step(G.partial_ready_cast(cov, (1n + nc : Nat), (1n + f : Nat)), G.EvDeliver{})) == G.Degraded{} : G.Phase}

# --- Layer 2: 4-Way Eval Baseline Ratchet (recall in basis points 0..10000) ---

# Failing any hard deterministic invariant blocks immediately, regardless of trial count.
law eval_blocks_bad_fidelity:
  for cov: Bool
  for fb: Bool
  for t: Nat
  for mt: Nat
  for r: Nat
  for br: Nat
  for fp: Nat
  for bfp: Nat
  {G.eval_decide(False{}, cov, fb, t, mt, r, br, fp, bfp) == G.Block{} : G.EvalVerdict}

law eval_blocks_bad_coverage:
  for fid: Bool
  for fb: Bool
  for t: Nat
  for mt: Nat
  for r: Nat
  for br: Nat
  for fp: Nat
  for bfp: Nat
  {G.eval_decide(fid, False{}, fb, t, mt, r, br, fp, bfp) == G.Block{} : G.EvalVerdict}

law eval_blocks_bad_fallback:
  for fid: Bool
  for cov: Bool
  for t: Nat
  for mt: Nat
  for r: Nat
  for br: Nat
  for fp: Nat
  for bfp: Nat
  {G.eval_decide(fid, cov, False{}, t, mt, r, br, fp, bfp) == G.Block{} : G.EvalVerdict}

# With hard invariants true and trials < min_trials, borderline recall drop asks for RetryEval.
law eval_retries_under_min_trials:
  for +t: Nat
  for rem: Nat
  for +r: Nat
  for d: Nat
  for +fp: Nat
  {G.eval_decide(True{}, True{}, True{}, t, (1n + rem + t : Nat), r, (1n + d + r : Nat), fp, fp) == G.RetryEval{} : G.EvalVerdict}

# Once trials >= min_trials, pure recall regression (without FP improvement) Blocks.
law eval_blocks_pure_recall_drop:
  for +mt: Nat
  for ex: Nat
  for +r: Nat
  for d: Nat
  for +bfp: Nat
  for e: Nat
  {G.eval_decide(True{}, True{}, True{}, (1n + ex + mt : Nat), (1n + mt : Nat), r, (1n + d + r : Nat), (e + bfp : Nat), bfp) == G.Block{} : G.EvalVerdict}

# Once trials >= min_trials, pure FP rise (without recall improvement) Blocks.
law eval_blocks_pure_fp_rise:
  for +mt: Nat
  for ex: Nat
  for +r: Nat
  for d: Nat
  for +bfp: Nat
  for e: Nat
  {G.eval_decide(True{}, True{}, True{}, (1n + ex + mt : Nat), (1n + mt : Nat), r, (d + r : Nat), (1n + e + bfp : Nat), bfp) == G.Block{} : G.EvalVerdict}

# Once trials >= min_trials, a Pareto trade-off (recall strictly up, FP strictly up) Escalates to Sol.
law eval_escalates_pareto_tradeoff:
  for +mt: Nat
  for ex: Nat
  for +br: Nat
  for g: Nat
  for +bfp: Nat
  for e: Nat
  {G.eval_decide(True{}, True{}, True{}, (1n + ex + mt : Nat), (1n + mt : Nat), (1n + g + br : Nat), br, (1n + e + bfp : Nat), bfp) == G.Escalate{} : G.EvalVerdict}

# Positive liveness (Lesson #737): hard laws true, trials >= min_trials, no regression -> Allow.
law eval_allows_clean_pass:
  for +mt: Nat
  for ex: Nat
  for +br: Nat
  for g: Nat
  for +fp: Nat
  for s: Nat
  {G.eval_decide(True{}, True{}, True{}, (1n + ex + mt : Nat), (1n + mt : Nat), (g + br : Nat), br, fp, (s + fp : Nat)) == G.Allow{} : G.EvalVerdict}

# Zero observed trials can never pass, even when min_trials is zero.
law eval_zero_trials_retries:
  for mt: Nat
  for r: Nat
  for br: Nat
  for fp: Nat
  for bfp: Nat
  {G.eval_decide(True{}, True{}, True{}, 0n, mt, r, br, fp, bfp) == G.RetryEval{} : G.EvalVerdict}
