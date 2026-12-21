# Pure reducer for the #44 Spell Reliability Gatekeeper (4-way contract).
# Zero I/O. Compiled directly to laws/spell_gate/gate.mjs for the TS host edge.

import Base

type ModelHonesty is Data:
  Primary{}
  DisclosedFallback{}
  Unverifiable{}
  SilentFallback{}

type RetryReason is Data:
  RetryCoverage{}
  RetryQuotes{}
  RetryVerify{}

type RefuseReason is Data:
  RSilentFallback{}
  RUnverifiable{}
  REmptyManifest{}
  RBounceLimit{}

type Phase is Data:
  Running{}
  Delivered{}
  Degraded{}
  Retry{reason: RetryReason}
  Refused{reason: RefuseReason}

type VerifierSt is Data:
  VNotRun{}
  VPassed{sampled: Nat, clean_sampled: Nat}
  VFailed{}

type CastSt is Data:
  CastSt{
    manifest: Nat,
    covered: Nat,
    not_covered: Nat,
    findings: Nat,
    bad_quotes: Nat,
    honesty: ModelHonesty,
    strict_models: Bool,
    require_clean_sample: Bool,
    verifier: VerifierSt,
    bounces: Nat,
    max_bounces: Nat,
    phase: Phase
  }

type Ev is Data:
  EvWorker{covered: Bool, honesty: ModelHonesty, findings: Nat, bad_quotes: Nat}
  EvResolveQuotes{fixed: Nat, dropped_findings: Nat}
  EvVerifyPass{sampled: Nat, clean_sampled: Nat}
  EvVerifyFail{}
  EvDeliver{}

type EvalVerdict is Data:
  Allow{}
  RetryEval{}
  Escalate{}
  Block{}

# --- Accessors ---

def honesty(s: CastSt) -> ModelHonesty:
  match s:
    case CastSt{_, _, _, _, _, h, _, _, _, _, _, _}:
      h

def phase(s: CastSt) -> Phase:
  match s:
    case CastSt{_, _, _, _, _, _, _, _, _, _, _, p}:
      p

def phase_is_usable(p: Phase) -> Bool:
  match p:
    case Delivered{}:
      True{}
    case Degraded{}:
      True{}
    case Running{}:
      False{}
    case Retry{_}:
      False{}
    case Refused{_}:
      False{}

def is_usable(s: CastSt) -> Bool:
  phase_is_usable(phase(s))

# --- Constructors & Law Test Helpers ---

def new_cast(manifest: Nat, strict_models: Bool, require_clean_sample: Bool, max_bounces: Nat) -> CastSt:
  CastSt{manifest, 0n, 0n, 0n, 0n, Primary{}, strict_models, require_clean_sample, VNotRun{}, 0n, max_bounces, Running{}}

def with_honesty(s: CastSt, h: ModelHonesty) -> CastSt:
  match s:
    case CastSt{m, cov, nc, f, bq, _, sm, rcs, v, b, mb, p}:
      CastSt{m, cov, nc, f, bq, h, sm, rcs, v, b, mb, p}

def with_strict_honesty(s: CastSt, sm: Bool, h: ModelHonesty) -> CastSt:
  match s:
    case CastSt{m, cov, nc, f, bq, _, _, rcs, v, b, mb, p}:
      CastSt{m, cov, nc, f, bq, h, sm, rcs, v, b, mb, p}

def with_empty_manifest(s: CastSt) -> CastSt:
  match s:
    case CastSt{_, cov, nc, f, bq, _, sm, rcs, v, b, mb, p}:
      CastSt{0n, cov, nc, f, bq, Primary{}, sm, rcs, v, b, mb, p}

def with_missing_coverage(s: CastSt, m: Nat, cov: Nat, nc: Nat) -> CastSt:
  match s:
    case CastSt{_, _, _, f, bq, _, sm, rcs, v, _, mb, p}:
      CastSt{m, cov, nc, f, bq, Primary{}, sm, rcs, v, 0n, mb, p}

def with_bad_quotes_ready(s: CastSt, bq: Nat) -> CastSt:
  match s:
    case CastSt{_, _, _, f, _, _, sm, rcs, v, _, mb, p}:
      CastSt{1n, 1n, 0n, f, bq, Primary{}, sm, rcs, v, 0n, mb, p}

def with_findings_unverified(s: CastSt, f: Nat, v: VerifierSt) -> CastSt:
  match s:
    case CastSt{_, _, _, _, _, _, sm, rcs, _, _, mb, p}:
      CastSt{1n, 1n, 0n, f, 0n, Primary{}, sm, rcs, v, 0n, mb, p}

def with_empty_missing_clean(s: CastSt, v: VerifierSt) -> CastSt:
  match s:
    case CastSt{_, _, _, _, _, _, sm, _, _, _, mb, p}:
      CastSt{1n, 1n, 0n, 0n, 0n, Primary{}, sm, True{}, v, 0n, mb, p}

def with_clean_bounces(s: CastSt, b: Nat, mb: Nat) -> CastSt:
  match s:
    case CastSt{_, cov, nc, f, bq, _, sm, rcs, v, _, _, p}:
      CastSt{1n, cov, nc, f, bq, Primary{}, sm, rcs, v, b, mb, p}

def spotless_ready_cast(+m: Nat, f: Nat) -> CastSt:
  CastSt{m, m, 0n, f, 0n, Primary{}, True{}, True{}, VPassed{1n, 0n}, 0n, 1n, Running{}}

def fallback_ready_cast(+m: Nat, f: Nat) -> CastSt:
  CastSt{m, m, 0n, f, 0n, DisclosedFallback{}, True{}, True{}, VPassed{1n, 0n}, 0n, 1n, Running{}}

def partial_ready_cast(+cov: Nat, +nc: Nat, f: Nat) -> CastSt:
  CastSt{Nat.add(cov, nc), cov, nc, f, 0n, Primary{}, True{}, True{}, VPassed{1n, 0n}, 0n, 1n, Running{}}

# --- Honesty Lattice (Primary < DisclosedFallback < Unverifiable < SilentFallback) ---

def merge_honesty(cur: ModelHonesty, next: ModelHonesty) -> ModelHonesty:
  match cur next:
    case SilentFallback{} _:
      SilentFallback{}
    case _ SilentFallback{}:
      SilentFallback{}
    case Unverifiable{} _:
      Unverifiable{}
    case _ Unverifiable{}:
      Unverifiable{}
    case DisclosedFallback{} _:
      DisclosedFallback{}
    case _ DisclosedFallback{}:
      DisclosedFallback{}
    case Primary{} Primary{}:
      Primary{}

# --- Delivery Phase Evaluation ---

def is_pos(n: Nat) -> Bool:
  match n:
    case 0n:
      False{}
    case 1n+_:
      True{}

def verifier_passed_ok(findings: Nat, require_clean: Bool, sampled: Nat, clean_sampled: Nat) -> Bool:
  match findings:
    case 1n+_:
      is_pos(sampled)
    case 0n:
      match require_clean:
        case False{}:
          True{}
        case True{}:
          is_pos(clean_sampled)

def verifier_ok(v: VerifierSt, findings: Nat, require_clean: Bool) -> Bool:
  match v:
    case VNotRun{}:
      False{}
    case VFailed{}:
      False{}
    case VPassed{sampled, clean_sampled}:
      verifier_passed_ok(findings, require_clean, sampled, clean_sampled)

def deliver_final(h: ModelHonesty, nc: Nat) -> Phase:
  match h nc:
    case Primary{} 0n:
      Delivered{}
    case _ _:
      Degraded{}

def deliver_after_verifier(ok: Bool, h: ModelHonesty, nc: Nat) -> Phase:
  match ok:
    case False{}:
      Retry{RetryVerify{}}
    case True{}:
      deliver_final(h, nc)

def deliver_after_quotes(bq: Nat, v: VerifierSt, f: Nat, rcs: Bool, h: ModelHonesty, nc: Nat) -> Phase:
  match bq:
    case 1n+_:
      Retry{RetryQuotes{}}
    case 0n:
      deliver_after_verifier(verifier_ok(v, f, rcs), h, nc)

def deliver_after_coverage(cov_ok: Bool, bq: Nat, v: VerifierSt, f: Nat, rcs: Bool, h: ModelHonesty, nc: Nat) -> Phase:
  match cov_ok:
    case False{}:
      Retry{RetryCoverage{}}
    case True{}:
      deliver_after_quotes(bq, v, f, rcs, h, nc)

def deliver_after_bounces(over: Bool, m: Nat, cov: Nat, +nc: Nat, bq: Nat, v: VerifierSt, f: Nat, rcs: Bool, h: ModelHonesty) -> Phase:
  match over:
    case True{}:
      Refused{RBounceLimit{}}
    case False{}:
      deliver_after_coverage(Nat.is_eq(Nat.add(cov, nc), m), bq, v, f, rcs, h, nc)

def deliver_after_manifest(m: Nat, cov: Nat, +nc: Nat, bq: Nat, v: VerifierSt, f: Nat, rcs: Bool, b: Nat, mb: Nat, h: ModelHonesty) -> Phase:
  match m:
    case 0n:
      Refused{REmptyManifest{}}
    case 1n+mp:
      deliver_after_bounces(Nat.is_gt(b, mb), 1n+mp, cov, nc, bq, v, f, rcs, h)

def deliver_phase(m: Nat, cov: Nat, +nc: Nat, f: Nat, bq: Nat, h: ModelHonesty, sm: Bool, rcs: Bool, v: VerifierSt, b: Nat, mb: Nat) -> Phase:
  match h sm:
    case SilentFallback{} _:
      Refused{RSilentFallback{}}
    case Unverifiable{} True{}:
      Refused{RUnverifiable{}}
    case Unverifiable{} False{}:
      deliver_after_manifest(m, cov, nc, bq, v, f, rcs, b, mb, Unverifiable{})
    case Primary{} _:
      deliver_after_manifest(m, cov, nc, bq, v, f, rcs, b, mb, Primary{})
    case DisclosedFallback{} _:
      deliver_after_manifest(m, cov, nc, bq, v, f, rcs, b, mb, DisclosedFallback{})

# --- Reducer Step ---

def step_worker(m: Nat, cov: Nat, nc: Nat, f: Nat, bq: Nat, h: ModelHonesty, sm: Bool, rcs: Bool, b: Nat, mb: Nat, w_cov: Bool, w_h: ModelHonesty, w_f: Nat, w_bq: Nat) -> CastSt:
  match w_cov:
    case True{}:
      CastSt{m, 1n+cov, nc, Nat.add(f, w_f), Nat.add(bq, w_bq), merge_honesty(h, w_h), sm, rcs, VNotRun{}, b, mb, Running{}}
    case False{}:
      CastSt{m, cov, 1n+nc, Nat.add(f, w_f), Nat.add(bq, w_bq), merge_honesty(h, w_h), sm, rcs, VNotRun{}, b, mb, Running{}}

def step(s: CastSt, e: Ev) -> CastSt:
  match s e:
    case CastSt{m, cov, nc, f, bq, h, sm, rcs, _, b, mb, _} EvWorker{w_cov, w_h, w_f, w_bq}:
      step_worker(m, cov, nc, f, bq, h, sm, rcs, b, mb, w_cov, w_h, w_f, w_bq)
    case CastSt{m, cov, nc, f, bq, h, sm, rcs, _, b, mb, _} EvResolveQuotes{fixed, dropped}:
      CastSt{m, cov, nc, Nat.sub(f, dropped), Nat.sub(bq, fixed), h, sm, rcs, VNotRun{}, b, mb, Running{}}
    case CastSt{m, cov, nc, f, bq, h, sm, rcs, _, b, mb, _} EvVerifyPass{sampled, clean_sampled}:
      CastSt{m, cov, nc, f, bq, h, sm, rcs, VPassed{sampled, clean_sampled}, b, mb, Running{}}
    case CastSt{m, cov, nc, f, bq, h, sm, rcs, _, b, mb, _} EvVerifyFail{}:
      CastSt{m, cov, nc, f, bq, h, sm, rcs, VFailed{}, 1n+b, mb, Running{}}
    case CastSt{+m, +cov, +nc, +f, +bq, +h, +sm, +rcs, +v, +b, +mb, _} EvDeliver{}:
      CastSt{m, cov, nc, f, bq, h, sm, rcs, v, b, mb, deliver_phase(m, cov, nc, f, bq, h, sm, rcs, v, b, mb)}

# --- Layer 2: 4-Way Eval Baseline Ratchet ---

def eval_metrics(rec_cmp: Cmp, fp_cmp: Cmp) -> EvalVerdict:
  match rec_cmp fp_cmp:
    case LT{} LT{}:
      Escalate{}
    case LT{} EQ{}:
      Block{}
    case LT{} GT{}:
      Block{}
    case EQ{} LT{}:
      Allow{}
    case EQ{} EQ{}:
      Allow{}
    case EQ{} GT{}:
      Block{}
    case GT{} LT{}:
      Allow{}
    case GT{} EQ{}:
      Allow{}
    case GT{} GT{}:
      Escalate{}

def eval_with_trials(enough: Bool, recall_bp: Nat, base_recall_bp: Nat, fp: Nat, base_fp: Nat) -> EvalVerdict:
  match enough:
    case False{}:
      RetryEval{}
    case True{}:
      eval_metrics(Nat.cmp(recall_bp, base_recall_bp), Nat.cmp(fp, base_fp))

def eval_decide(
  fidelity_ok: Bool,
  coverage_ok: Bool,
  fallback_ok: Bool,
  trials: Nat,
  min_trials: Nat,
  recall_bp: Nat,
  base_recall_bp: Nat,
  fp: Nat,
  base_fp: Nat
) -> EvalVerdict:
  match fidelity_ok coverage_ok fallback_ok:
    case True{} True{} True{}:
      match trials:
        case 0n:
          RetryEval{}
        case 1n+t:
          eval_with_trials(Nat.is_ge(1n+t, min_trials), recall_bp, base_recall_bp, fp, base_fp)
    case _ _ _:
      Block{}
