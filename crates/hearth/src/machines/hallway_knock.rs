//! Hallway Knock SQL lifecycle (`docs/state-machines/hallway-knock.md`).

use super::{IllegalTransition, StateAtom, Transition, step_table};
use serde::{Deserialize, Serialize};

pub const MACHINE: &str = "hallway_knock";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HallwayKnockStatus {
    Pending,
    Claimed,
    Started,
    Completed,
    Failed,
    Expired,
}

impl StateAtom for HallwayKnockStatus {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Pending, "pending"),
        (Self::Claimed, "claimed"),
        (Self::Started, "started"),
        (Self::Completed, "completed"),
        (Self::Failed, "failed"),
        (Self::Expired, "expired"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnockEvent {
    Claim,
    SettleStarted,
    SettleCompleted,
    SettleFailed,
    Expire,
}

impl StateAtom for KnockEvent {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Claim, "claim"),
        (Self::SettleStarted, "settle_started"),
        (Self::SettleCompleted, "settle_completed"),
        (Self::SettleFailed, "settle_failed"),
        (Self::Expire, "expire"),
    ];
}

pub const EDGES: &[(HallwayKnockStatus, KnockEvent, HallwayKnockStatus)] = {
    use HallwayKnockStatus as S;
    use KnockEvent as E;
    &[
        (S::Pending, E::Claim, S::Claimed),
        (S::Claimed, E::Claim, S::Claimed),
        (S::Claimed, E::SettleStarted, S::Started),
        (S::Started, E::SettleCompleted, S::Completed),
        (S::Claimed, E::SettleFailed, S::Failed),
        (S::Started, E::SettleFailed, S::Failed),
        (S::Claimed, E::Expire, S::Failed),
        (S::Started, E::Expire, S::Failed),
        (S::Pending, E::Expire, S::Expired),
    ]
};

pub fn step(
    knock_id: impl Into<String>,
    from: HallwayKnockStatus,
    event: KnockEvent,
) -> Result<(HallwayKnockStatus, Transition), IllegalTransition<HallwayKnockStatus, KnockEvent>> {
    step_table(MACHINE, EDGES, knock_id, from, event)
}
