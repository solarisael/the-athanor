//! Single authoritative Self-Restart state machine (`docs/state-machines/restart.md`).
//! Replaces both `akasha/restart` inline SQL guards and `host/portable` `RestartRecord.stage`.
//! Terminal states (`Verified`, `Failed`, `Expired`) are strictly absorbing.

use super::{IllegalTransition, StateAtom, Transition, step_table};
use serde::{Deserialize, Serialize};

pub const MACHINE: &str = "restart_intent";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestartState {
    Requested,
    Exiting,
    Claimed,
    Relaunching,
    Verified,
    Failed,
    Expired,
}

impl StateAtom for RestartState {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Requested, "requested"),
        (Self::Exiting, "exiting"),
        (Self::Claimed, "claimed"),
        (Self::Relaunching, "relaunching"),
        (Self::Verified, "verified"),
        (Self::Failed, "failed"),
        (Self::Expired, "expired"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestartEvent {
    ArmExit,
    KeeperClaim,
    BeginRelaunch,
    VerifySuccessor,
    Fail,
    Expire,
}

impl StateAtom for RestartEvent {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::ArmExit, "arm_exit"),
        (Self::KeeperClaim, "keeper_claim"),
        (Self::BeginRelaunch, "begin_relaunch"),
        (Self::VerifySuccessor, "verify_successor"),
        (Self::Fail, "fail"),
        (Self::Expire, "expire"),
    ];
}

pub const EDGES: &[(RestartState, RestartEvent, RestartState)] = {
    use RestartEvent as E;
    use RestartState as S;
    &[
        (S::Requested, E::ArmExit, S::Exiting),
        (S::Requested, E::Fail, S::Failed),
        (S::Requested, E::Expire, S::Expired),
        (S::Exiting, E::KeeperClaim, S::Claimed),
        (S::Exiting, E::Fail, S::Failed),
        (S::Exiting, E::Expire, S::Expired),
        (S::Claimed, E::BeginRelaunch, S::Relaunching),
        (S::Claimed, E::Fail, S::Failed),
        (S::Claimed, E::Expire, S::Expired),
        (S::Relaunching, E::VerifySuccessor, S::Verified),
        (S::Relaunching, E::Fail, S::Failed),
        (S::Relaunching, E::Expire, S::Expired),
    ]
};

pub fn step(
    intent_id: impl Into<String>,
    from: RestartState,
    event: RestartEvent,
) -> Result<(RestartState, Transition), IllegalTransition<RestartState, RestartEvent>> {
    step_table(MACHINE, EDGES, intent_id, from, event)
}
