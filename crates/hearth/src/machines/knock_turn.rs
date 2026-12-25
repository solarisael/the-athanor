//! Recipient-side Hallway Knock turn planner (`docs/state-machines/hallway-knock.md`).
//! Impossible states (ended-before-started, missing ended_elapsed_ms on ended turn) are unconstructible.

use serde::{Deserialize, Serialize};

pub const START_SETTLE_LIMIT_MS: u64 = 25_000;
pub const TURN_START_LIMIT_MS: u64 = 60_000;
pub const COMPLETION_SETTLE_LIMIT_MS: u64 = 25_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case", deny_unknown_fields)]
pub enum KnockTurnPhase {
    Undelivered {},
    DeliveredAwaitingStart { delivered_elapsed_ms: u64, expires_in_ms: i64 },
    DeliveredRunning { delivered_elapsed_ms: u64, expires_in_ms: i64 },
    DeliveredEnded { delivered_elapsed_ms: u64, ended_elapsed_ms: u64 },
    StartSettled { delivered_elapsed_ms: u64, expires_in_ms: i64 },
    Running { expires_in_ms: i64 },
    Ended { ended_elapsed_ms: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnockTurnFailure {
    StartSettleTimeout,
    TurnStartTimeout,
    CompletionSettleTimeout,
    TurnExpiredBeforeEnd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum KnockTurnAction {
    Deliver {},
    SettleStarted {},
    SettleStartedAndCompleted {},
    SettleCompleted {},
    Wait {},
    Fail { reason: KnockTurnFailure },
}

fn live_or(elapsed: u64, limit: u64, timeout: KnockTurnFailure, expires_in_ms: i64, ok: KnockTurnAction) -> KnockTurnAction {
    if elapsed >= limit {
        KnockTurnAction::Fail { reason: timeout }
    } else if expires_in_ms <= 0 {
        KnockTurnAction::Fail { reason: KnockTurnFailure::TurnExpiredBeforeEnd }
    } else {
        ok
    }
}

fn ended_or(delivered_elapsed_ms: Option<u64>, ended_elapsed_ms: u64, ok: KnockTurnAction) -> KnockTurnAction {
    if delivered_elapsed_ms.is_some_and(|e| e >= START_SETTLE_LIMIT_MS) {
        KnockTurnAction::Fail { reason: KnockTurnFailure::StartSettleTimeout }
    } else if ended_elapsed_ms >= COMPLETION_SETTLE_LIMIT_MS {
        KnockTurnAction::Fail { reason: KnockTurnFailure::CompletionSettleTimeout }
    } else {
        ok
    }
}

pub fn plan_knock_turn(phase: KnockTurnPhase) -> KnockTurnAction {
    match phase {
        KnockTurnPhase::Undelivered {} => KnockTurnAction::Deliver {},
        KnockTurnPhase::DeliveredAwaitingStart { delivered_elapsed_ms, expires_in_ms }
        | KnockTurnPhase::DeliveredRunning { delivered_elapsed_ms, expires_in_ms } => {
            live_or(delivered_elapsed_ms, START_SETTLE_LIMIT_MS, KnockTurnFailure::StartSettleTimeout, expires_in_ms, KnockTurnAction::SettleStarted {})
        }
        KnockTurnPhase::DeliveredEnded { delivered_elapsed_ms, ended_elapsed_ms } => {
            ended_or(Some(delivered_elapsed_ms), ended_elapsed_ms, KnockTurnAction::SettleStartedAndCompleted {})
        }
        KnockTurnPhase::StartSettled { delivered_elapsed_ms, expires_in_ms } => {
            live_or(delivered_elapsed_ms, TURN_START_LIMIT_MS, KnockTurnFailure::TurnStartTimeout, expires_in_ms, KnockTurnAction::Wait {})
        }
        KnockTurnPhase::Running { expires_in_ms } => {
            live_or(0, u64::MAX, KnockTurnFailure::TurnStartTimeout, expires_in_ms, KnockTurnAction::Wait {})
        }
        KnockTurnPhase::Ended { ended_elapsed_ms } => {
            ended_or(None, ended_elapsed_ms, KnockTurnAction::SettleCompleted {})
        }
    }
}
