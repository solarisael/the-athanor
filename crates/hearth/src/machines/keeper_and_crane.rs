//! Keeper supervision FSM and Crane outbox delivery FSM (`docs/state-machines/minor.md`).

use super::{IllegalTransition, StateAtom, Transition, step_table};
use serde::{Deserialize, Serialize};

pub const KEEPER_MACHINE: &str = "omp_keeper";
pub const CRANE_MACHINE: &str = "crane_outbox";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeeperPhase {
    Supervising,
    QueryingStatus,
    Claiming,
    Relaunching,
    Verifying,
    Halted,
}

impl StateAtom for KeeperPhase {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Supervising, "supervising"),
        (Self::QueryingStatus, "querying_status"),
        (Self::Claiming, "claiming"),
        (Self::Relaunching, "relaunching"),
        (Self::Verifying, "verifying"),
        (Self::Halted, "halted"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeeperEvent {
    ChildExit87,
    IntentReady,
    NoIntent,
    Claimed,
    Spawned,
    Verified,
    Halt,
}

impl StateAtom for KeeperEvent {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::ChildExit87, "child_exit_87"),
        (Self::IntentReady, "intent_ready"),
        (Self::NoIntent, "no_intent"),
        (Self::Claimed, "claimed"),
        (Self::Spawned, "spawned"),
        (Self::Verified, "verified"),
        (Self::Halt, "halt"),
    ];
}

pub const KEEPER_EDGES: &[(KeeperPhase, KeeperEvent, KeeperPhase)] = {
    use KeeperEvent as E;
    use KeeperPhase as S;
    &[
        (S::Supervising, E::ChildExit87, S::QueryingStatus),
        (S::Supervising, E::Halt, S::Halted),
        (S::QueryingStatus, E::IntentReady, S::Claiming),
        (S::QueryingStatus, E::NoIntent, S::Halted),
        (S::Claiming, E::Claimed, S::Relaunching),
        (S::Claiming, E::Halt, S::Halted),
        (S::Relaunching, E::Spawned, S::Verifying),
        (S::Relaunching, E::Halt, S::Halted),
        (S::Verifying, E::Verified, S::Supervising),
        (S::Verifying, E::Halt, S::Halted),
    ]
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CraneOutboxState {
    Pending,
    Leased,
    Published,
    DeadLetter,
}

impl StateAtom for CraneOutboxState {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Pending, "pending"),
        (Self::Leased, "leased"),
        (Self::Published, "published"),
        (Self::DeadLetter, "dead_letter"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CraneOutboxEvent {
    Lease,
    Publish,
    Retry,
    Exhaust,
}

impl StateAtom for CraneOutboxEvent {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Lease, "lease"),
        (Self::Publish, "publish"),
        (Self::Retry, "retry"),
        (Self::Exhaust, "exhaust"),
    ];
}

pub const CRANE_EDGES: &[(CraneOutboxState, CraneOutboxEvent, CraneOutboxState)] = {
    use CraneOutboxEvent as E;
    use CraneOutboxState as S;
    &[
        (S::Pending, E::Lease, S::Leased),
        (S::Leased, E::Publish, S::Published),
        (S::Leased, E::Retry, S::Pending),
        (S::Leased, E::Exhaust, S::DeadLetter),
    ]
};

pub fn step_keeper(
    keeper_id: impl Into<String>,
    from: KeeperPhase,
    event: KeeperEvent,
) -> Result<(KeeperPhase, Transition), IllegalTransition<KeeperPhase, KeeperEvent>> {
    step_table(KEEPER_MACHINE, KEEPER_EDGES, keeper_id, from, event)
}

pub fn step_crane(
    outbox_id: impl Into<String>,
    from: CraneOutboxState,
    event: CraneOutboxEvent,
) -> Result<(CraneOutboxState, Transition), IllegalTransition<CraneOutboxState, CraneOutboxEvent>> {
    step_table(CRANE_MACHINE, CRANE_EDGES, outbox_id, from, event)
}
