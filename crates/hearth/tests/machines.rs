use hearth::machines::{
    authority::{self, RecordAuthority},
    chat_say::{self, SayPhase},
    docket::{self, AcceptanceVerdict, AttemptState, GoalStatus, QuestState},
    giga::{self, GigaQueueState, GigaReviewState},
    hallway_knock::{self, HallwayKnockStatus},
    install::{self, InstallPhase, RollbackTarget},
    is_terminal,
    keeper_and_crane::{self, CraneOutboxState, KeeperPhase},
    knock_turn::{self, KnockTurnAction, KnockTurnFailure, KnockTurnPhase},
    orihon,
    restart::{self, RestartState},
    spells::{
        self, CastDecision, CastDecisionInput, CastPhase, EvalDecisionInput, EvalVerdict,
        ModelHonesty, RefuseReason, RetryReason, VerifierStatus,
    },
    spirits, step_table,
    worker_lifecycle::{self, InstancePhase, SwarmState},
    StateAtom,
};
use hearth_ids::NonEmptyText;
use std::collections::HashSet;

fn assert_atoms_and_matrix<S, E>(machine: &'static str, edges: &[(S, E, S)], terminals: &[S])
where
    S: StateAtom + std::fmt::Debug + std::hash::Hash + serde::Serialize + for<'de> serde::Deserialize<'de>,
    E: StateAtom + std::fmt::Debug + std::hash::Hash + serde::Serialize + for<'de> serde::Deserialize<'de>,
{
    // Transition labels and direct enum serialization are separate surfaces.
    fn check_names<T: StateAtom + std::fmt::Debug + serde::Serialize + for<'de> serde::Deserialize<'de>>() {
        let mut labels = HashSet::new();
        for &(atom, name) in T::NAMES {
            assert!(labels.insert(name), "duplicate transition label {name}");
            assert_eq!(atom.as_str(), name);
            assert_eq!(T::parse(name), Some(atom));
            let wire = serde_json::to_value(atom).unwrap();
            assert_eq!(serde_json::from_value::<T>(wire).unwrap(), atom);
        }
        assert_eq!(T::parse("__bad__"), None);
    }

    check_names::<S>();
    check_names::<E>();

    // No duplicate (from, event) keys in EDGES
    let mut seen = HashSet::new();
    for &(from, ev, _) in edges {
        assert!(seen.insert((from, ev)), "duplicate edge ({from:?}, {ev:?}) in {machine}");
    }

    // Terminals absorbing, non-terminals have at least one exit
    for &t in terminals {
        assert!(is_terminal(edges, t), "{machine}: terminal {t:?} must have 0 exits");
    }
    for &(s, _) in S::NAMES {
        if !terminals.contains(&s) {
            assert!(!is_terminal(edges, s), "{machine}: non-terminal {s:?} is a dead-end");
        }
    }

    // Check the interpreter and emitted audit metadata against each declared edge.
    for &(from, event, to) in edges {
        let (got, tr) = step_table(machine, edges, "subject", from, event).unwrap();
        assert_eq!(got, to);
        assert_eq!((tr.machine, tr.subject_id.as_str()), (machine, "subject"));
        assert_eq!((tr.from, tr.event, tr.to), (from.as_str(), event.as_str(), to.as_str()));
    }
    for &(from, _) in S::NAMES {
        for &(event, _) in E::NAMES {
            if !seen.contains(&(from, event)) {
                assert!(step_table(machine, edges, "subject", from, event).is_err(),
                    "{machine}: illegal ({from:?}, {event:?}) must fail");
            }
        }
    }
}

#[test]
fn exhaustive_matrices_and_serde_for_all_machines() {
    assert_atoms_and_matrix(hallway_knock::MACHINE, hallway_knock::EDGES, &[HallwayKnockStatus::Completed, HallwayKnockStatus::Failed, HallwayKnockStatus::Expired]);
    assert_atoms_and_matrix(docket::GOAL_MACHINE, docket::GOAL_EDGES, &[GoalStatus::Archived]);
    assert_atoms_and_matrix(docket::QUEST_MACHINE, docket::QUEST_EDGES, &[QuestState::Settled, QuestState::Abandoned]);
    assert_atoms_and_matrix(docket::ATTEMPT_MACHINE, docket::ATTEMPT_EDGES, &[AttemptState::Yielded, AttemptState::Reclaimed, AttemptState::Settled]);
    assert_atoms_and_matrix(restart::MACHINE, restart::EDGES, &[RestartState::Verified, RestartState::Failed, RestartState::Expired]);
    assert_atoms_and_matrix(giga::QUEUE_MACHINE, giga::QUEUE_EDGES, &[GigaQueueState::Done, GigaQueueState::DeadLetter]);
    assert_atoms_and_matrix(giga::REVIEW_MACHINE, giga::REVIEW_EDGES, &[GigaReviewState::Promoted, GigaReviewState::Dismissed]);
    assert_atoms_and_matrix(giga::WORKER_MACHINE, giga::WORKER_EDGES, &[]);
    assert_atoms_and_matrix(authority::MACHINE, authority::EDGES, &[RecordAuthority::Superseded, RecordAuthority::Archived]);
    assert_atoms_and_matrix(worker_lifecycle::SWARM_MACHINE, worker_lifecycle::SWARM_EDGES, &[SwarmState::Disposed]);
    assert_atoms_and_matrix(worker_lifecycle::INSTANCE_MACHINE, worker_lifecycle::INSTANCE_EDGES, &[InstancePhase::Retired]);
    assert_atoms_and_matrix(spells::CAST_MACHINE, spells::CAST_EDGES, &[CastPhase::Delivered, CastPhase::Degraded, CastPhase::Refused]);
    assert_atoms_and_matrix(chat_say::MACHINE, chat_say::EDGES, &[SayPhase::Settled, SayPhase::TimedOut, SayPhase::Refused]);
    assert_atoms_and_matrix(orihon::MODE_MACHINE, orihon::MODE_EDGES, &[]);
    assert_atoms_and_matrix(orihon::VIEW_MACHINE, orihon::VIEW_EDGES, &[]);
    assert_atoms_and_matrix(spirits::MACHINE, spirits::EDGES, &[]);
    assert_atoms_and_matrix(install::MACHINE, install::EDGES, &[InstallPhase::Committed, InstallPhase::RolledBack, InstallPhase::Failed]);
    assert_atoms_and_matrix(keeper_and_crane::KEEPER_MACHINE, keeper_and_crane::KEEPER_EDGES, &[KeeperPhase::Halted]);
    assert_atoms_and_matrix(keeper_and_crane::CRANE_MACHINE, keeper_and_crane::CRANE_EDGES, &[CraneOutboxState::Published, CraneOutboxState::DeadLetter]);

    // Auxiliary StateAtom & deny_unknown_fields round-trips
    for &(v, n) in AcceptanceVerdict::NAMES { assert_eq!(AcceptanceVerdict::parse(n), Some(v)); }
    for &(v, n) in ModelHonesty::NAMES { assert_eq!(ModelHonesty::parse(n), Some(v)); }
    for &(v, n) in EvalVerdict::NAMES { assert_eq!(EvalVerdict::parse(n), Some(v)); }

    let rb = RollbackTarget {
        previous_version: NonEmptyText::parse("0.7.2.1").unwrap(),
        backup_path: NonEmptyText::parse("/backups/pre.dump").unwrap(),
    };
    let rb_wire = serde_json::to_string(&rb).unwrap();
    assert_eq!(serde_json::from_str::<RollbackTarget>(&rb_wire).unwrap(), rb);
    assert!(serde_json::from_str::<RollbackTarget>(r#"{"previous_version":"1","backup_path":"a","extra":1}"#).is_err());
}

#[test]
fn spell_delivery_and_evaluation_respect_honesty_and_evidence() {
    let spotless = CastDecisionInput {
        strict_models: true,
        honesty: ModelHonesty::Primary,
        manifest_targets: 5,
        covered: 5,
        not_covered: 0,
        findings: 2,
        bad_quotes: 0,
        clean_sample_required: false,
        verifier: VerifierStatus::Passed { findings_sampled: 2, clean_sampled: 0 },
        bounces: 0,
        max_bounces: 2,
    };
    assert_eq!(spells::evaluate_cast(&spotless), CastDecision::Delivered {});

    let tainted = ModelHonesty::Primary.join(ModelHonesty::SilentFallback).join(ModelHonesty::Primary);
    assert_eq!(spells::evaluate_cast(&CastDecisionInput { honesty: tainted, ..spotless }),
               CastDecision::Refused { reason: RefuseReason::SilentFallback });
    assert_eq!(spells::evaluate_cast(&CastDecisionInput { honesty: ModelHonesty::DisclosedFallback, ..spotless }),
               CastDecision::Degraded {});
    // 2. strict_unverifiable_refuses vs non-strict Unverifiable degrades
    assert_eq!(
        spells::evaluate_cast(&CastDecisionInput { strict_models: true, honesty: ModelHonesty::Unverifiable, ..spotless }),
        CastDecision::Refused { reason: RefuseReason::Unverifiable }
    );
    assert_eq!(
        spells::evaluate_cast(&CastDecisionInput { strict_models: false, honesty: ModelHonesty::Unverifiable, ..spotless }),
        CastDecision::Degraded {}
    );
    // 3. empty_manifest_refuses
    assert_eq!(
        spells::evaluate_cast(&CastDecisionInput { manifest_targets: 0, covered: 0, ..spotless }),
        CastDecision::Refused { reason: RefuseReason::EmptyManifest }
    );
    // 4. partial_coverage_degrades vs missing/over-counted coverage retries (Bend2 exact ==)
    assert_eq!(
        spells::evaluate_cast(&CastDecisionInput { covered: 4, not_covered: 1, ..spotless }),
        CastDecision::Degraded {}
    );
    assert_eq!(
        spells::evaluate_cast(&CastDecisionInput { covered: 6, not_covered: 0, ..spotless }),
        CastDecision::Retry { reason: RetryReason::Coverage }
    );
    assert_eq!(
        spells::evaluate_cast(&CastDecisionInput { covered: u32::MAX, not_covered: 1, manifest_targets: u32::MAX, ..spotless }),
        CastDecision::Retry { reason: RetryReason::Coverage }
    );
    assert_eq!(
        spells::evaluate_cast(&CastDecisionInput { covered: 3, not_covered: 1, ..spotless }),
        CastDecision::Retry { reason: RetryReason::Coverage }
    );
    // 5. bad quotes retries; bounces == max_bounces still retries, bounces > max_bounces refuses!
    assert_eq!(
        spells::evaluate_cast(&CastDecisionInput { bad_quotes: 1, bounces: 2, max_bounces: 2, ..spotless }),
        CastDecision::Retry { reason: RetryReason::Quotes }
    );
    assert_eq!(
        spells::evaluate_cast(&CastDecisionInput { bounces: 3, max_bounces: 2, ..spotless }),
        CastDecision::Refused { reason: RefuseReason::BounceLimit }
    );
    // 6. verifier laws (NotRun, Failed, 0 findings_sampled, 0 clean_sampled when armed)
    assert_eq!(
        spells::evaluate_cast(&CastDecisionInput { verifier: VerifierStatus::NotRun {}, ..spotless }),
        CastDecision::Retry { reason: RetryReason::Verify }
    );
    assert_eq!(
        spells::evaluate_cast(&CastDecisionInput { verifier: VerifierStatus::Failed {}, ..spotless }),
        CastDecision::Retry { reason: RetryReason::Verify }
    );
    assert_eq!(
        spells::evaluate_cast(&CastDecisionInput { verifier: VerifierStatus::Passed { findings_sampled: 0, clean_sampled: 1 }, ..spotless }),
        CastDecision::Retry { reason: RetryReason::Verify }
    );
    assert_eq!(
        spells::evaluate_cast(&CastDecisionInput {
            findings: 0,
            clean_sample_required: true,
            verifier: VerifierStatus::Passed { findings_sampled: 0, clean_sampled: 0 },
            ..spotless
        }),
        CastDecision::Retry { reason: RetryReason::Verify }
    );

    // 7. All 9 eval ratchet laws
    let clean_eval = EvalDecisionInput {
        fidelity_ok: true, coverage_ok: true, fallback_ok: true,
        trials: 3, min_trials: 3,
        recall_bps: 9000, base_recall_bps: 8500,
        fp_bps: 200, base_fp_bps: 200,
    };
    assert_eq!(spells::evaluate_ratchet(&clean_eval), EvalVerdict::Allow);
    assert_eq!(spells::evaluate_ratchet(&EvalDecisionInput { fidelity_ok: false, ..clean_eval }), EvalVerdict::Block);
    assert_eq!(spells::evaluate_ratchet(&EvalDecisionInput { coverage_ok: false, ..clean_eval }), EvalVerdict::Block);
    assert_eq!(spells::evaluate_ratchet(&EvalDecisionInput { fallback_ok: false, ..clean_eval }), EvalVerdict::Block);
    assert_eq!(spells::evaluate_ratchet(&EvalDecisionInput { trials: 0, min_trials: 0, ..clean_eval }), EvalVerdict::RetryEval);
    assert_eq!(spells::evaluate_ratchet(&EvalDecisionInput { trials: 2, min_trials: 3, recall_bps: 8000, ..clean_eval }), EvalVerdict::RetryEval);
    assert_eq!(spells::evaluate_ratchet(&EvalDecisionInput { recall_bps: 8000, fp_bps: 200, ..clean_eval }), EvalVerdict::Block);
    assert_eq!(spells::evaluate_ratchet(&EvalDecisionInput { recall_bps: 8500, fp_bps: 300, ..clean_eval }), EvalVerdict::Block);
    assert_eq!(spells::evaluate_ratchet(&EvalDecisionInput { recall_bps: 9200, fp_bps: 300, ..clean_eval }), EvalVerdict::Escalate);
    assert_eq!(spells::evaluate_ratchet(&EvalDecisionInput { recall_bps: 8000, fp_bps: 100, ..clean_eval }), EvalVerdict::Escalate);
    assert_eq!(spells::evaluate_ratchet(&EvalDecisionInput { trials: 0, fidelity_ok: false, ..clean_eval }), EvalVerdict::Block);
}

#[test]
fn knock_expiry_distinguishes_unclaimed_from_failed_delivery() {
    use hallway_knock::{HallwayKnockStatus::*, KnockEvent::*};
    let step = |from, event| hallway_knock::step("knock", from, event).map(|(state, _)| state);

    assert_eq!(step(Pending, Expire), Ok(Expired));
    let claimed = step(Pending, Claim).unwrap();
    assert_eq!(step(claimed, Expire), Ok(Failed));
    assert!(step(claimed, SettleCompleted).is_err());
    let started = step(claimed, SettleStarted).unwrap();
    assert_eq!(step(started, Expire), Ok(Failed));
    assert_eq!(step(started, SettleCompleted), Ok(Completed));
}

#[test]
fn knock_turn_distinguishes_delivery_completion_and_expiry_deadlines() {
    use knock_turn::{plan_knock_turn as plan, KnockTurnAction::*, KnockTurnFailure::*, KnockTurnPhase::*};
    let waiting = |ms| StartSettled { delivered_elapsed_ms: ms, expires_in_ms: 1 };
    let fast_end = |ms| DeliveredEnded { delivered_elapsed_ms: ms, ended_elapsed_ms: 1 };

    assert_eq!(plan(StartSettled { delivered_elapsed_ms: 1, expires_in_ms: 0 }), Fail { reason: TurnExpiredBeforeEnd });
    assert_eq!(plan(waiting(59_999)), Wait {});
    assert_eq!(plan(waiting(60_000)), Fail { reason: TurnStartTimeout });
    assert_eq!(plan(fast_end(24_999)), SettleStartedAndCompleted {});
    assert_eq!(plan(fast_end(25_000)), Fail { reason: StartSettleTimeout });
    assert_eq!(plan(Ended { ended_elapsed_ms: 24_999 }), SettleCompleted {});
    assert_eq!(plan(Ended { ended_elapsed_ms: 25_000 }), Fail { reason: CompletionSettleTimeout });
    assert_eq!(plan(DeliveredEnded { delivered_elapsed_ms: 25_000, ended_elapsed_ms: 25_000 }),
               Fail { reason: StartSettleTimeout });
    assert!(serde_json::from_str::<KnockTurnPhase>(r#"{"phase":"undelivered","junk":1}"#).is_err());
}


#[test]
fn auxiliary_hearth_types_round_trip_and_reject_unknown_fields() {

    let phases = [
        KnockTurnPhase::Undelivered {},
        KnockTurnPhase::DeliveredAwaitingStart { delivered_elapsed_ms: 10, expires_in_ms: 5000 },
        KnockTurnPhase::DeliveredRunning { delivered_elapsed_ms: 20, expires_in_ms: 4000 },
        KnockTurnPhase::DeliveredEnded { delivered_elapsed_ms: 30, ended_elapsed_ms: 5 },
        KnockTurnPhase::StartSettled { delivered_elapsed_ms: 40, expires_in_ms: 3000 },
        KnockTurnPhase::Running { expires_in_ms: 2000 },
        KnockTurnPhase::Ended { ended_elapsed_ms: 100 },
    ];
    for p in phases {
        let s = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<KnockTurnPhase>(&s).unwrap(), p);
    }

    let actions = [
        KnockTurnAction::Deliver {},
        KnockTurnAction::SettleStarted {},
        KnockTurnAction::SettleStartedAndCompleted {},
        KnockTurnAction::SettleCompleted {},
        KnockTurnAction::Wait {},
        KnockTurnAction::Fail { reason: KnockTurnFailure::StartSettleTimeout },
        KnockTurnAction::Fail { reason: KnockTurnFailure::TurnStartTimeout },
        KnockTurnAction::Fail { reason: KnockTurnFailure::CompletionSettleTimeout },
        KnockTurnAction::Fail { reason: KnockTurnFailure::TurnExpiredBeforeEnd },
    ];
    for a in actions {
        let s = serde_json::to_string(&a).unwrap();
        assert_eq!(serde_json::from_str::<KnockTurnAction>(&s).unwrap(), a);
    }
    assert!(serde_json::from_str::<KnockTurnAction>(r#"{"action":"wait","extra":1}"#).is_err());

    let verifiers = [
        VerifierStatus::NotRun {},
        VerifierStatus::Failed {},
        VerifierStatus::Passed { findings_sampled: 3, clean_sampled: 1 },
    ];
    for v in verifiers {
        let s = serde_json::to_string(&v).unwrap();
        assert_eq!(serde_json::from_str::<VerifierStatus>(&s).unwrap(), v);
    }
    assert!(serde_json::from_str::<VerifierStatus>(r#"{"status":"not_run","extra":1}"#).is_err());

    let decisions = [
        CastDecision::Delivered {},
        CastDecision::Degraded {},
        CastDecision::Retry { reason: RetryReason::Coverage },
        CastDecision::Retry { reason: RetryReason::Quotes },
        CastDecision::Retry { reason: RetryReason::Verify },
        CastDecision::Refused { reason: RefuseReason::SilentFallback },
        CastDecision::Refused { reason: RefuseReason::Unverifiable },
        CastDecision::Refused { reason: RefuseReason::EmptyManifest },
        CastDecision::Refused { reason: RefuseReason::BounceLimit },
    ];
    for d in decisions {
        let s = serde_json::to_string(&d).unwrap();
        assert_eq!(serde_json::from_str::<CastDecision>(&s).unwrap(), d);
    }
    assert!(serde_json::from_str::<CastDecision>(r#"{"outcome":"delivered","extra":1}"#).is_err());

    for &(v, _) in AcceptanceVerdict::NAMES {
        assert_eq!(serde_json::from_str::<AcceptanceVerdict>(&serde_json::to_string(&v).unwrap()).unwrap(), v);
    }
    for &(v, _) in ModelHonesty::NAMES {
        assert_eq!(serde_json::from_str::<ModelHonesty>(&serde_json::to_string(&v).unwrap()).unwrap(), v);
    }
    for &(v, _) in EvalVerdict::NAMES {
        assert_eq!(serde_json::from_str::<EvalVerdict>(&serde_json::to_string(&v).unwrap()).unwrap(), v);
    }
}
