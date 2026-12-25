//! Spell Cast & Eval Ratchet state machine (`docs/state-machines/spells.md`, `laws/spell_gate/LAWS.bend`).
//! Matches all 21 formal Bend2 laws and makes terminal cast phases strictly absorbing.

use super::{IllegalTransition, StateAtom, Transition, step_table};
use serde::{Deserialize, Serialize};

pub const CAST_MACHINE: &str = "spell_cast";

/// Monotone 4-state model honesty lattice: `Primary < DisclosedFallback < Unverifiable < SilentFallback`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelHonesty {
    Primary,
    DisclosedFallback,
    Unverifiable,
    SilentFallback,
}

impl StateAtom for ModelHonesty {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Primary, "primary"),
        (Self::DisclosedFallback, "disclosed_fallback"),
        (Self::Unverifiable, "unverifiable"),
        (Self::SilentFallback, "silent_fallback"),
    ];
}

impl ModelHonesty {
    pub fn join(self, other: Self) -> Self {
        self.max(other)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CastPhase {
    Running,
    Retrying,
    Delivered,
    Degraded,
    Refused,
}

impl StateAtom for CastPhase {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Running, "running"),
        (Self::Retrying, "retrying"),
        (Self::Delivered, "delivered"),
        (Self::Degraded, "degraded"),
        (Self::Refused, "refused"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CastEvent {
    BounceRetry,
    ResumeAttempt,
    DeliverClean,
    DeliverDegraded,
    Refuse,
}

impl StateAtom for CastEvent {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::BounceRetry, "bounce_retry"),
        (Self::ResumeAttempt, "resume_attempt"),
        (Self::DeliverClean, "deliver_clean"),
        (Self::DeliverDegraded, "deliver_degraded"),
        (Self::Refuse, "refuse"),
    ];
}

pub const CAST_EDGES: &[(CastPhase, CastEvent, CastPhase)] = {
    use CastEvent as E;
    use CastPhase as S;
    &[
        (S::Running, E::BounceRetry, S::Retrying),
        (S::Running, E::DeliverClean, S::Delivered),
        (S::Running, E::DeliverDegraded, S::Degraded),
        (S::Running, E::Refuse, S::Refused),
        (S::Retrying, E::ResumeAttempt, S::Running),
        (S::Retrying, E::Refuse, S::Refused),
    ]
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum VerifierStatus {
    NotRun {},
    Failed {},
    Passed { findings_sampled: u32, clean_sampled: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CastDecisionInput {
    pub strict_models: bool,
    pub honesty: ModelHonesty,
    pub manifest_targets: u32,
    pub covered: u32,
    pub not_covered: u32,
    pub findings: u32,
    pub bad_quotes: u32,
    pub clean_sample_required: bool,
    pub verifier: VerifierStatus,
    pub bounces: u32,
    pub max_bounces: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetryReason {
    Coverage,
    Quotes,
    Verify,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefuseReason {
    SilentFallback,
    Unverifiable,
    EmptyManifest,
    BounceLimit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case", deny_unknown_fields)]
pub enum CastDecision {
    Delivered {},
    Degraded {},
    Retry { reason: RetryReason },
    Refused { reason: RefuseReason },
}

fn verifier_satisfied(input: &CastDecisionInput) -> bool {
    match input.verifier {
        VerifierStatus::Passed { findings_sampled, clean_sampled } => {
            let f_ok = input.findings == 0 || findings_sampled > 0;
            let c_ok = !(input.findings == 0 && input.clean_sample_required) || clean_sampled > 0;
            f_ok && c_ok
        }
        VerifierStatus::NotRun {} | VerifierStatus::Failed {} => false,
    }
}

/// Exact Rust mirror of `laws/spell_gate/LAWS.bend` cast laws.
pub fn evaluate_cast(input: &CastDecisionInput) -> CastDecision {
    if input.honesty == ModelHonesty::SilentFallback {
        return CastDecision::Refused { reason: RefuseReason::SilentFallback };
    }
    if input.strict_models && input.honesty == ModelHonesty::Unverifiable {
        return CastDecision::Refused { reason: RefuseReason::Unverifiable };
    }
    if input.manifest_targets == 0 {
        return CastDecision::Refused { reason: RefuseReason::EmptyManifest };
    }
    if input.bounces > input.max_bounces {
        return CastDecision::Refused { reason: RefuseReason::BounceLimit };
    }
    if u64::from(input.covered) + u64::from(input.not_covered) != u64::from(input.manifest_targets) {
        return CastDecision::Retry { reason: RetryReason::Coverage };
    }
    if input.bad_quotes > 0 {
        return CastDecision::Retry { reason: RetryReason::Quotes };
    }
    if !verifier_satisfied(input) {
        return CastDecision::Retry { reason: RetryReason::Verify };
    }
    let spotless = input.honesty == ModelHonesty::Primary && input.not_covered == 0;
    if spotless { CastDecision::Delivered {} } else { CastDecision::Degraded {} }
}

pub fn decision_to_event(decision: CastDecision) -> CastEvent {
    match decision {
        CastDecision::Delivered {} => CastEvent::DeliverClean,
        CastDecision::Degraded {} => CastEvent::DeliverDegraded,
        CastDecision::Retry { .. } => CastEvent::BounceRetry,
        CastDecision::Refused { .. } => CastEvent::Refuse,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvalVerdict {
    Allow,
    RetryEval,
    Escalate,
    Block,
}

impl StateAtom for EvalVerdict {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Allow, "allow"),
        (Self::RetryEval, "retry_eval"),
        (Self::Escalate, "escalate"),
        (Self::Block, "block"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EvalDecisionInput {
    pub fidelity_ok: bool,
    pub coverage_ok: bool,
    pub fallback_ok: bool,
    pub trials: u32,
    pub min_trials: u32,
    pub recall_bps: u32,
    pub base_recall_bps: u32,
    pub fp_bps: u32,
    pub base_fp_bps: u32,
}

/// Exact Rust mirror of `laws/spell_gate/LAWS.bend` 4-way eval baseline ratchet.
pub fn evaluate_ratchet(i: &EvalDecisionInput) -> EvalVerdict {
    if !(i.fidelity_ok && i.coverage_ok && i.fallback_ok) {
        return EvalVerdict::Block;
    }
    if i.trials == 0 || i.trials < i.min_trials {
        return EvalVerdict::RetryEval;
    }
    let recall_down = i.recall_bps < i.base_recall_bps;
    let fp_up = i.fp_bps > i.base_fp_bps;
    match (recall_down, fp_up) {
        (false, false) => EvalVerdict::Allow,
        (false, true) if i.recall_bps > i.base_recall_bps => EvalVerdict::Escalate,
        (true, false) if i.fp_bps < i.base_fp_bps => EvalVerdict::Escalate,
        _ => EvalVerdict::Block,
    }
}

pub fn step_cast(
    cast_id: impl Into<String>,
    from: CastPhase,
    event: CastEvent,
) -> Result<(CastPhase, Transition), IllegalTransition<CastPhase, CastEvent>> {
    step_table(CAST_MACHINE, CAST_EDGES, cast_id, from, event)
}
