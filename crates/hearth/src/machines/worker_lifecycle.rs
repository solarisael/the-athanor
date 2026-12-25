//! Worker & Swarm lifecycle (`docs/state-machines/worker-lifecycle.md`).
//! Pure, JSON-free, right-only transitions. Budget exhaustion retires the worker directly
//! without relying on an adapter follow-up round-trip.

use super::{IllegalTransition, StateAtom, Transition, step_table};
use serde::{Deserialize, Serialize};

pub const SWARM_MACHINE: &str = "worker_swarm";
pub const INSTANCE_MACHINE: &str = "worker_instance";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmState {
    Open,
    Disposed,
}

impl StateAtom for SwarmState {
    const NAMES: &'static [(Self, &'static str)] =
        &[(Self::Open, "open"), (Self::Disposed, "disposed")];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmEvent {
    Dispose,
}

impl StateAtom for SwarmEvent {
    const NAMES: &'static [(Self, &'static str)] = &[(Self::Dispose, "dispose")];
}

pub const SWARM_EDGES: &[(SwarmState, SwarmEvent, SwarmState)] =
    &[(SwarmState::Open, SwarmEvent::Dispose, SwarmState::Disposed)];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstancePhase {
    Reserved,
    Starting,
    Working,
    HandoffPending,
    Settled,
    Retired,
}

impl StateAtom for InstancePhase {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Reserved, "reserved"),
        (Self::Starting, "starting"),
        (Self::Working, "working"),
        (Self::HandoffPending, "handoff_pending"),
        (Self::Settled, "settled"),
        (Self::Retired, "retired"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstanceEvent {
    BindSession,
    BeginWork,
    RequestHandoff,
    Settle,
    BudgetExhausted,
    Retire,
}

impl StateAtom for InstanceEvent {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::BindSession, "bind_session"),
        (Self::BeginWork, "begin_work"),
        (Self::RequestHandoff, "request_handoff"),
        (Self::Settle, "settle"),
        (Self::BudgetExhausted, "budget_exhausted"),
        (Self::Retire, "retire"),
    ];
}

pub const INSTANCE_EDGES: &[(InstancePhase, InstanceEvent, InstancePhase)] = {
    use InstanceEvent as E;
    use InstancePhase as S;
    &[
        (S::Reserved, E::BindSession, S::Starting),
        (S::Reserved, E::Retire, S::Retired),
        (S::Starting, E::BeginWork, S::Working),
        (S::Starting, E::Retire, S::Retired),
        (S::Working, E::RequestHandoff, S::HandoffPending),
        (S::Working, E::Settle, S::Settled),
        (S::Working, E::BudgetExhausted, S::Retired),
        (S::Working, E::Retire, S::Retired),
        (S::HandoffPending, E::Settle, S::Settled),
        (S::HandoffPending, E::BudgetExhausted, S::Retired),
        (S::HandoffPending, E::Retire, S::Retired),
        (S::Settled, E::Retire, S::Retired),
    ]
};

pub fn step_swarm(
    swarm_id: impl Into<String>,
    from: SwarmState,
    event: SwarmEvent,
) -> Result<(SwarmState, Transition), IllegalTransition<SwarmState, SwarmEvent>> {
    step_table(SWARM_MACHINE, SWARM_EDGES, swarm_id, from, event)
}

pub fn step_instance(
    instance_id: impl Into<String>,
    from: InstancePhase,
    event: InstanceEvent,
) -> Result<(InstancePhase, Transition), IllegalTransition<InstancePhase, InstanceEvent>> {
    step_table(INSTANCE_MACHINE, INSTANCE_EDGES, instance_id, from, event)
}
