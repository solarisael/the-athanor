# Machine-checked proofs for every law in LAWS.bend (#44 Spell Gatekeeper).

import Base
import ./spell_gate.bend as G
import ./LAWS.bend as Laws

# --- Nat & Cmp Arithmetic Lemmas ---

def add_zero_r(a: Nat) -> {a == Nat.add(a, 0n) : Nat}:
  match a:
    case 0n:
      {==}
    case 1n+p:
      %add_zero_r(p) : {1n+p == 1n+_ : Nat}
      {==}

def add_succ_r(a: Nat, b: Nat) -> {1n+Nat.add(a, b) == Nat.add(a, 1n+b) : Nat}:
  match a:
    case 0n:
      {==}
    case 1n+p:
      %add_succ_r(p, b) : {1n+1n+Nat.add(p, b) == 1n+_ : Nat}
      {==}

def add_assoc(a: Nat, b: Nat, c: Nat) -> {Nat.add(a, Nat.add(b, c)) == Nat.add(Nat.add(a, b), c) : Nat}:
  match a:
    case 0n:
      {==}
    case 1n+p:
      %add_assoc(p, b, c) : {1n+Nat.add(p, Nat.add(b, c)) == 1n+_ : Nat}
      {==}

def cmp_refl(a: Nat) -> {EQ{} == Nat.cmp(a, a) : Cmp}:
  match a:
    case 0n:
      {==}
    case 1n+p:
      cmp_refl(p)

def cmp_succ_gt(a: Nat) -> {GT{} == Nat.cmp(1n+a, a) : Cmp}:
  match a:
    case 0n:
      {==}
    case 1n+p:
      cmp_succ_gt(p)

def cmp_lt_add(+a: Nat, +k: Nat) -> {LT{} == Nat.cmp(a, 1n+Nat.add(k, a)) : Cmp}:
  match a:
    case 0n:
      {==}
    case 1n+p:
      %add_succ_r(k, p) : {LT{} == Nat.cmp(p, _) : Cmp}
      cmp_lt_add(p, k)

def cmp_gt_add(+a: Nat, +k: Nat) -> {GT{} == Nat.cmp(1n+Nat.add(k, a), a) : Cmp}:
  match a:
    case 0n:
      {==}
    case 1n+p:
      %add_succ_r(k, p) : {GT{} == Nat.cmp(_, p) : Cmp}
      cmp_gt_add(p, k)

def zero_not_gt(mb: Nat) -> {False{} == Cmp.is_gt(Nat.cmp(0n, mb)) : Bool}:
  match mb:
    case 0n:
      {==}
    case 1n+_:
      {==}

def cmp_ge_add(a: Nat, k: Nat) -> {True{} == Cmp.is_ge(Nat.cmp(Nat.add(k, a), a)) : Bool}:
  match k:
    case 0n:
      %cmp_refl(a) : {True{} == Cmp.is_ge(_) : Bool}
      {==}
    case 1n+kp:
      %cmp_gt_add(a, kp) : {True{} == Cmp.is_ge(_) : Bool}
      {==}

# --- Helper Lemmas for Cast Delivery ---

def failed_after_coverage(cov_ok: Bool, bq: Nat, f: Nat, rcs: Bool, h: G.ModelHonesty, nc: Nat) -> {G.phase_is_usable(G.deliver_after_coverage(cov_ok, bq, G.VFailed{}, f, rcs, h, nc)) == False{} : Bool}:
  match cov_ok:
    case False{}:
      {==}
    case True{}:
      match bq:
        case 1n+_:
          {==}
        case 0n:
          {==}

def failed_after_bounces(over: Bool, m: Nat, cov: Nat, +nc: Nat, bq: Nat, f: Nat, rcs: Bool, h: G.ModelHonesty) -> {G.phase_is_usable(G.deliver_after_bounces(over, m, cov, nc, bq, G.VFailed{}, f, rcs, h)) == False{} : Bool}:
  match over:
    case True{}:
      {==}
    case False{}:
      failed_after_coverage(Nat.is_eq(Nat.add(cov, nc), m), bq, f, rcs, h, nc)

def failed_after_manifest(m: Nat, cov: Nat, +nc: Nat, bq: Nat, f: Nat, rcs: Bool, b: Nat, mb: Nat, h: G.ModelHonesty) -> {G.phase_is_usable(G.deliver_after_manifest(m, cov, nc, bq, G.VFailed{}, f, rcs, b, mb, h)) == False{} : Bool}:
  match m:
    case 0n:
      {==}
    case 1n+mp:
      failed_after_bounces(Nat.is_gt(b, mb), 1n+mp, cov, nc, bq, f, rcs, h)

# --- Layer 1 Proofs ---

def Laws.silent_fallback_is_sticky(s, cov, f, bq):
  match s:
    case G.CastSt{m, c, nc, sf, sbq, h, sm, rcs, v, b, mb, p}:
      match cov:
        case True{}:
          {==}
        case False{}:
          {==}

def Laws.silent_fallback_refuses(s):
  match s:
    case G.CastSt{m, cov, nc, f, bq, h, sm, rcs, v, b, mb, p}:
      {==}

def Laws.strict_unverifiable_refuses(s):
  match s:
    case G.CastSt{m, cov, nc, f, bq, h, sm, rcs, v, b, mb, p}:
      {==}

# --- Layer 3 Proofs ---

def Laws.empty_manifest_refuses(s):
  match s:
    case G.CastSt{m, cov, nc, f, bq, h, sm, rcs, v, b, mb, p}:
      {==}

def Laws.missing_coverage_retries(cov, nc, gap, s):
  match s:
    case G.CastSt{m, scov, snc, f, bq, h, sm, rcs, v, b, mb, p}:
      %zero_not_gt(mb) : {G.deliver_after_bounces(_, 1n+Nat.add(Nat.add(gap, cov), nc), cov, nc, bq, v, f, rcs, G.Primary{}) == G.Retry{G.RetryCoverage{}} : G.Phase}
      %add_assoc(gap, cov, nc) : {G.deliver_after_coverage(Cmp.is_eq(Nat.cmp(Nat.add(cov, nc), 1n+_)), bq, v, f, rcs, G.Primary{}, nc) == G.Retry{G.RetryCoverage{}} : G.Phase}
      %cmp_lt_add(Nat.add(cov, nc), gap) : {G.deliver_after_coverage(Cmp.is_eq(_), bq, v, f, rcs, G.Primary{}, nc) == G.Retry{G.RetryCoverage{}} : G.Phase}
      {==}

def Laws.unverified_quote_retries(q, s):
  match s:
    case G.CastSt{m, cov, nc, f, bq, h, sm, rcs, v, b, mb, p}:
      match mb:
        case 0n:
          {==}
        case 1n+_:
          {==}

def Laws.findings_without_sample_retries(f, cs, s):
  match s:
    case G.CastSt{m, cov, nc, sf, bq, h, sm, rcs, v, b, mb, p}:
      match mb:
        case 0n:
          {==}
        case 1n+_:
          {==}

def Laws.findings_not_run_retries(f, s):
  match s:
    case G.CastSt{m, cov, nc, sf, bq, h, sm, rcs, v, b, mb, p}:
      match mb:
        case 0n:
          {==}
        case 1n+_:
          {==}

def Laws.empty_findings_missing_clean_sample_retries(fs, s):
  match s:
    case G.CastSt{m, cov, nc, f, bq, h, sm, rcs, v, b, mb, p}:
      match mb:
        case 0n:
          {==}
        case 1n+_:
          {==}

def Laws.bounce_blocks_immediate_delivery(s):
  match s:
    case G.CastSt{m, cov, nc, f, bq, h, sm, rcs, v, b, mb, p}:
      match h sm:
        case G.SilentFallback{} _:
          {==}
        case G.Unverifiable{} True{}:
          {==}
        case G.Unverifiable{} False{}:
          failed_after_manifest(m, cov, nc, bq, f, rcs, 1n+b, mb, G.Unverifiable{})
        case G.Primary{} _:
          failed_after_manifest(m, cov, nc, bq, f, rcs, 1n+b, mb, G.Primary{})
        case G.DisclosedFallback{} _:
          failed_after_manifest(m, cov, nc, bq, f, rcs, 1n+b, mb, G.DisclosedFallback{})

def Laws.bounce_overflow_locks_refused(mb, s):
  match s:
    case G.CastSt{m, cov, nc, f, bq, h, sm, rcs, v, b, smb, p}:
      %cmp_succ_gt(mb) : {G.deliver_after_bounces(Cmp.is_gt(_), 1n, cov, nc, bq, G.VFailed{}, f, rcs, G.Primary{}) == G.Refused{G.RBounceLimit{}} : G.Phase}
      {==}

# --- Spotless vs Degraded Proofs ---

def Laws.spotless_cast_delivers(n, f):
  %add_zero_r(n) : {G.deliver_after_coverage(Cmp.is_eq(Nat.cmp(_, n)), 0n, G.VPassed{1n, 0n}, 1n+f, True{}, G.Primary{}, 0n) == G.Delivered{} : G.Phase}
  %cmp_refl(n) : {G.deliver_after_coverage(Cmp.is_eq(_), 0n, G.VPassed{1n, 0n}, 1n+f, True{}, G.Primary{}, 0n) == G.Delivered{} : G.Phase}
  {==}

def Laws.disclosed_fallback_degrades(n, f):
  %add_zero_r(n) : {G.deliver_after_coverage(Cmp.is_eq(Nat.cmp(_, n)), 0n, G.VPassed{1n, 0n}, 1n+f, True{}, G.DisclosedFallback{}, 0n) == G.Degraded{} : G.Phase}
  %cmp_refl(n) : {G.deliver_after_coverage(Cmp.is_eq(_), 0n, G.VPassed{1n, 0n}, 1n+f, True{}, G.DisclosedFallback{}, 0n) == G.Degraded{} : G.Phase}
  {==}

def Laws.partial_coverage_degrades(cov, nc, f):
  %add_succ_r(cov, nc) : {G.deliver_after_manifest(_, cov, 1n+nc, 0n, G.VPassed{1n, 0n}, 1n+f, True{}, 0n, 1n, G.Primary{}) == G.Degraded{} : G.Phase}
  %add_succ_r(cov, nc) : {G.deliver_after_coverage(Cmp.is_eq(Nat.cmp(_, 1n+Nat.add(cov, nc))), 0n, G.VPassed{1n, 0n}, 1n+f, True{}, G.Primary{}, 1n+nc) == G.Degraded{} : G.Phase}
  %cmp_refl(Nat.add(cov, nc)) : {G.deliver_after_coverage(Cmp.is_eq(_), 0n, G.VPassed{1n, 0n}, 1n+f, True{}, G.Primary{}, 1n+nc) == G.Degraded{} : G.Phase}
  {==}

# --- Layer 2 Eval Ratchet Proofs ---

def Laws.eval_blocks_bad_fidelity(cov, fb, t, mt, r, br, fp, bfp):
  {==}

def Laws.eval_blocks_bad_coverage(fid, fb, t, mt, r, br, fp, bfp):
  match fid:
    case False{}:
      {==}
    case True{}:
      {==}

def Laws.eval_blocks_bad_fallback(fid, cov, t, mt, r, br, fp, bfp):
  match fid cov:
    case False{} _:
      {==}
    case True{} False{}:
      {==}
    case True{} True{}:
      {==}

def Laws.eval_retries_under_min_trials(t, rem, r, d, fp):
  match t:
    case 0n:
      {==}
    case 1n+tp:
      %cmp_lt_add(1n+tp, rem) : {G.eval_with_trials(Cmp.is_ge(_), r, 1n+Nat.add(d, r), fp, fp) == G.RetryEval{} : G.EvalVerdict}
      {==}

def Laws.eval_zero_trials_retries(mt, r, br, fp, bfp):
  {==}

def Laws.eval_blocks_pure_recall_drop(mt, ex, r, d, bfp, e):
  match e:
    case 0n:
      %cmp_ge_add(mt, ex) : {G.eval_with_trials(_, r, 1n+Nat.add(d, r), bfp, bfp) == G.Block{} : G.EvalVerdict}
      %cmp_lt_add(r, d) : {G.eval_metrics(_, Nat.cmp(bfp, bfp)) == G.Block{} : G.EvalVerdict}
      %cmp_refl(bfp) : {G.eval_metrics(LT{}, _) == G.Block{} : G.EvalVerdict}
      {==}
    case 1n+ep:
      %cmp_ge_add(mt, ex) : {G.eval_with_trials(_, r, 1n+Nat.add(d, r), 1n+Nat.add(ep, bfp), bfp) == G.Block{} : G.EvalVerdict}
      %cmp_lt_add(r, d) : {G.eval_metrics(_, Nat.cmp(1n+Nat.add(ep, bfp), bfp)) == G.Block{} : G.EvalVerdict}
      %cmp_gt_add(bfp, ep) : {G.eval_metrics(LT{}, _) == G.Block{} : G.EvalVerdict}
      {==}

def Laws.eval_blocks_pure_fp_rise(mt, ex, r, d, bfp, e):
  match d:
    case 0n:
      %cmp_ge_add(mt, ex) : {G.eval_with_trials(_, r, r, 1n+Nat.add(e, bfp), bfp) == G.Block{} : G.EvalVerdict}
      %cmp_refl(r) : {G.eval_metrics(_, Nat.cmp(1n+Nat.add(e, bfp), bfp)) == G.Block{} : G.EvalVerdict}
      %cmp_gt_add(bfp, e) : {G.eval_metrics(EQ{}, _) == G.Block{} : G.EvalVerdict}
      {==}
    case 1n+dp:
      %cmp_ge_add(mt, ex) : {G.eval_with_trials(_, r, 1n+Nat.add(dp, r), 1n+Nat.add(e, bfp), bfp) == G.Block{} : G.EvalVerdict}
      %cmp_lt_add(r, dp) : {G.eval_metrics(_, Nat.cmp(1n+Nat.add(e, bfp), bfp)) == G.Block{} : G.EvalVerdict}
      %cmp_gt_add(bfp, e) : {G.eval_metrics(LT{}, _) == G.Block{} : G.EvalVerdict}
      {==}

def Laws.eval_escalates_pareto_tradeoff(mt, ex, br, g, bfp, e):
  %cmp_ge_add(mt, ex) : {G.eval_with_trials(_, 1n+Nat.add(g, br), br, 1n+Nat.add(e, bfp), bfp) == G.Escalate{} : G.EvalVerdict}
  %cmp_gt_add(br, g) : {G.eval_metrics(_, Nat.cmp(1n+Nat.add(e, bfp), bfp)) == G.Escalate{} : G.EvalVerdict}
  %cmp_gt_add(bfp, e) : {G.eval_metrics(GT{}, _) == G.Escalate{} : G.EvalVerdict}
  {==}

def Laws.eval_allows_clean_pass(mt, ex, br, g, fp, s):
  match g s:
    case 0n 0n:
      %cmp_ge_add(mt, ex) : {G.eval_with_trials(_, br, br, fp, fp) == G.Allow{} : G.EvalVerdict}
      %cmp_refl(br) : {G.eval_metrics(_, Nat.cmp(fp, fp)) == G.Allow{} : G.EvalVerdict}
      %cmp_refl(fp) : {G.eval_metrics(EQ{}, _) == G.Allow{} : G.EvalVerdict}
      {==}
    case 0n 1n+sp:
      %cmp_ge_add(mt, ex) : {G.eval_with_trials(_, br, br, fp, 1n+Nat.add(sp, fp)) == G.Allow{} : G.EvalVerdict}
      %cmp_refl(br) : {G.eval_metrics(_, Nat.cmp(fp, 1n+Nat.add(sp, fp))) == G.Allow{} : G.EvalVerdict}
      %cmp_lt_add(fp, sp) : {G.eval_metrics(EQ{}, _) == G.Allow{} : G.EvalVerdict}
      {==}
    case 1n+gp 0n:
      %cmp_ge_add(mt, ex) : {G.eval_with_trials(_, 1n+Nat.add(gp, br), br, fp, fp) == G.Allow{} : G.EvalVerdict}
      %cmp_gt_add(br, gp) : {G.eval_metrics(_, Nat.cmp(fp, fp)) == G.Allow{} : G.EvalVerdict}
      %cmp_refl(fp) : {G.eval_metrics(GT{}, _) == G.Allow{} : G.EvalVerdict}
      {==}
    case 1n+gp 1n+sp:
      %cmp_ge_add(mt, ex) : {G.eval_with_trials(_, 1n+Nat.add(gp, br), br, fp, 1n+Nat.add(sp, fp)) == G.Allow{} : G.EvalVerdict}
      %cmp_gt_add(br, gp) : {G.eval_metrics(_, Nat.cmp(fp, 1n+Nat.add(sp, fp))) == G.Allow{} : G.EvalVerdict}
      %cmp_lt_add(fp, sp) : {G.eval_metrics(GT{}, _) == G.Allow{} : G.EvalVerdict}
      {==}
