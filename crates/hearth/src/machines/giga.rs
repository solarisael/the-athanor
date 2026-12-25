//! GIGA event queue, candidate review, and room-worker state machines (`docs/state-machines/giga.md`).
//! Closes D2 (`Pending` is never purgable by queue maintenance), D3 (promotions use the same
//! transition table), D7 (explicit `LeaseExpired`), and replaces 7 loose Host worker flags.

use super::{IllegalTransition, StateAtom, Transition, step_table};
use serde::{Deserialize, Serialize};

pub const QUEUE_MACHINE: &str = "giga_queue";
pub const REVIEW_MACHINE: &str = "giga_review";
pub const WORKER_MACHINE: &str = "giga_worker";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GigaQueueState {
    Pending,
    Leased,
    Done,
    DeadLetter,
}

impl StateAtom for GigaQueueState {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Pending, "pending"),
        (Self::Leased, "leased"),
        (Self::Done, "done"),
        (Self::DeadLetter, "dead_letter"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GigaQueueEvent {
    Lease,
    Complete,
    Retry,
    LeaseExpired,
    Exhaust,
}

impl StateAtom for GigaQueueEvent {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Lease, "lease"),
        (Self::Complete, "complete"),
        (Self::Retry, "retry"),
        (Self::LeaseExpired, "lease_expired"),
        (Self::Exhaust, "exhaust"),
    ];
}

pub const QUEUE_EDGES: &[(GigaQueueState, GigaQueueEvent, GigaQueueState)] = {
    use GigaQueueEvent as E;
    use GigaQueueState as S;
    &[
        (S::Pending, E::Lease, S::Leased),
        (S::Leased, E::Complete, S::Done),
        (S::Leased, E::Retry, S::Pending),
        (S::Leased, E::LeaseExpired, S::Pending),
        (S::Leased, E::Exhaust, S::DeadLetter),
    ]
};

/// D2 guard: only completed or dead-lettered events may be purged by retention maintenance.
/// Claimable `Pending` events and active `Leased` events are NEVER purged.
pub const fn is_purgable_by_maintenance(state: GigaQueueState) -> bool {
    matches!(state, GigaQueueState::Done | GigaQueueState::DeadLetter)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GigaReviewState {
    Pending,
    Curio,
    Promoted,
    Dismissed,
}

impl StateAtom for GigaReviewState {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Pending, "pending"),
        (Self::Curio, "curio"),
        (Self::Promoted, "promoted"),
        (Self::Dismissed, "dismissed"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GigaReviewEvent {
    Promote,
    ParkCurio,
    Dismiss,
    Revisit,
}

impl StateAtom for GigaReviewEvent {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Promote, "promote"),
        (Self::ParkCurio, "park_curio"),
        (Self::Dismiss, "dismiss"),
        (Self::Revisit, "revisit"),
    ];
}

pub const REVIEW_EDGES: &[(GigaReviewState, GigaReviewEvent, GigaReviewState)] = {
    use GigaReviewEvent as E;
    use GigaReviewState as S;
    &[
        (S::Pending, E::Promote, S::Promoted),
        (S::Pending, E::ParkCurio, S::Curio),
        (S::Pending, E::Dismiss, S::Dismissed),
        (S::Curio, E::Promote, S::Promoted),
        (S::Curio, E::Dismiss, S::Dismissed),
        (S::Curio, E::Revisit, S::Pending),
    ]
};

/// Replaces the 7 loose fields on Host's `GigaRoomWorker`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GigaWorkerState {
    Idle,
    Disabled,
    Blocked,
    Running,
    Closing,
}

impl StateAtom for GigaWorkerState {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Idle, "idle"),
        (Self::Disabled, "disabled"),
        (Self::Blocked, "blocked"),
        (Self::Running, "running"),
        (Self::Closing, "closing"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GigaWorkerEvent {
    Enable,
    Disable,
    BlockPolicy,
    BeginClose,
    Closed,
}

impl StateAtom for GigaWorkerEvent {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Enable, "enable"),
        (Self::Disable, "disable"),
        (Self::BlockPolicy, "block_policy"),
        (Self::BeginClose, "begin_close"),
        (Self::Closed, "closed"),
    ];
}

pub const WORKER_EDGES: &[(GigaWorkerState, GigaWorkerEvent, GigaWorkerState)] = {
    use GigaWorkerEvent as E;
    use GigaWorkerState as S;
    &[
        (S::Idle, E::Enable, S::Running),
        (S::Idle, E::Disable, S::Disabled),
        (S::Idle, E::BlockPolicy, S::Blocked),
        (S::Disabled, E::Enable, S::Running),
        (S::Blocked, E::Enable, S::Running),
        (S::Blocked, E::Disable, S::Disabled),
        (S::Running, E::BeginClose, S::Closing),
        (S::Closing, E::Closed, S::Idle),
    ]
};

pub fn step_queue(
    event_id: impl Into<String>,
    from: GigaQueueState,
    event: GigaQueueEvent,
) -> Result<(GigaQueueState, Transition), IllegalTransition<GigaQueueState, GigaQueueEvent>> {
    step_table(QUEUE_MACHINE, QUEUE_EDGES, event_id, from, event)
}

pub fn step_review(
    candidate_id: impl Into<String>,
    from: GigaReviewState,
    event: GigaReviewEvent,
) -> Result<(GigaReviewState, Transition), IllegalTransition<GigaReviewState, GigaReviewEvent>> {
    step_table(REVIEW_MACHINE, REVIEW_EDGES, candidate_id, from, event)
}

pub fn step_worker(
    room: impl Into<String>,
    from: GigaWorkerState,
    event: GigaWorkerEvent,
) -> Result<(GigaWorkerState, Transition), IllegalTransition<GigaWorkerState, GigaWorkerEvent>> {
    step_table(WORKER_MACHINE, WORKER_EDGES, room, from, event)
}
