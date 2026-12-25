//! Docket cooperation plane state machines (`docs/state-machines/docket.md`).
//! Closes D1 (rejected acceptance exits `submitted` to `refused`), D3 (prunes 11 dead states),
//! and D7 (re-arm requires `GoalStatus::Active`).

use super::{IllegalTransition, StateAtom, Transition, step_table};
use serde::{Deserialize, Serialize};

pub const GOAL_MACHINE: &str = "docket_goal";
pub const QUEST_MACHINE: &str = "docket_quest";
pub const ATTEMPT_MACHINE: &str = "docket_attempt";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalStatus {
    Draft,
    Active,
    Completed,
    Archived,
}

impl StateAtom for GoalStatus {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Draft, "draft"),
        (Self::Active, "active"),
        (Self::Completed, "completed"),
        (Self::Archived, "archived"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalEvent {
    Activate,
    Complete,
    Archive,
}

impl StateAtom for GoalEvent {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Activate, "activate"),
        (Self::Complete, "complete"),
        (Self::Archive, "archive"),
    ];
}

pub const GOAL_EDGES: &[(GoalStatus, GoalEvent, GoalStatus)] = &[
    (GoalStatus::Draft, GoalEvent::Activate, GoalStatus::Active),
    (GoalStatus::Draft, GoalEvent::Archive, GoalStatus::Archived),
    (GoalStatus::Active, GoalEvent::Complete, GoalStatus::Completed),
    (GoalStatus::Active, GoalEvent::Archive, GoalStatus::Archived),
    (GoalStatus::Completed, GoalEvent::Archive, GoalStatus::Archived),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuestState {
    Draft,
    Offered,
    Claimed,
    Submitted,
    Refused,
    Settled,
    Abandoned,
}

impl StateAtom for QuestState {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Draft, "draft"),
        (Self::Offered, "offered"),
        (Self::Claimed, "claimed"),
        (Self::Submitted, "submitted"),
        (Self::Refused, "refused"),
        (Self::Settled, "settled"),
        (Self::Abandoned, "abandoned"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuestEvent {
    Offer,
    Claim,
    YieldLease,
    LeaseExpired,
    Submit,
    SettleAccepted,
    RejectSubmission,
    Reoffer,
    Abandon,
}

impl StateAtom for QuestEvent {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Offer, "offer"),
        (Self::Claim, "claim"),
        (Self::YieldLease, "yield_lease"),
        (Self::LeaseExpired, "lease_expired"),
        (Self::Submit, "submit"),
        (Self::SettleAccepted, "settle_accepted"),
        (Self::RejectSubmission, "reject_submission"),
        (Self::Reoffer, "reoffer"),
        (Self::Abandon, "abandon"),
    ];
}

pub const QUEST_EDGES: &[(QuestState, QuestEvent, QuestState)] = {
    use QuestEvent as E;
    use QuestState as S;
    &[
        (S::Draft, E::Offer, S::Offered),
        (S::Draft, E::Abandon, S::Abandoned),
        (S::Offered, E::Claim, S::Claimed),
        (S::Offered, E::Abandon, S::Abandoned),
        (S::Claimed, E::YieldLease, S::Offered),
        (S::Claimed, E::LeaseExpired, S::Offered),
        (S::Claimed, E::Submit, S::Submitted),
        (S::Claimed, E::Abandon, S::Abandoned),
        (S::Submitted, E::SettleAccepted, S::Settled),
        (S::Submitted, E::RejectSubmission, S::Refused),
        (S::Refused, E::Reoffer, S::Offered),
        (S::Refused, E::Abandon, S::Abandoned),
    ]
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptState {
    Active,
    Yielded,
    Reclaimed,
    Settled,
}

impl StateAtom for AttemptState {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Active, "active"),
        (Self::Yielded, "yielded"),
        (Self::Reclaimed, "reclaimed"),
        (Self::Settled, "settled"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptEvent {
    YieldLease,
    Reclaim,
    Settle,
}

impl StateAtom for AttemptEvent {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::YieldLease, "yield_lease"),
        (Self::Reclaim, "reclaim"),
        (Self::Settle, "settle"),
    ];
}

pub const ATTEMPT_EDGES: &[(AttemptState, AttemptEvent, AttemptState)] = &[
    (AttemptState::Active, AttemptEvent::YieldLease, AttemptState::Yielded),
    (AttemptState::Active, AttemptEvent::Reclaim, AttemptState::Reclaimed),
    (AttemptState::Active, AttemptEvent::Settle, AttemptState::Settled),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AcceptanceVerdict {
    Pending,
    Met,
    Rejected,
    NotApplicable,
}

impl StateAtom for AcceptanceVerdict {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Pending, "pending"),
        (Self::Met, "met"),
        (Self::Rejected, "rejected"),
        (Self::NotApplicable, "not_applicable"),
    ];
}

pub fn step_goal(
    goal_id: impl Into<String>,
    from: GoalStatus,
    event: GoalEvent,
) -> Result<(GoalStatus, Transition), IllegalTransition<GoalStatus, GoalEvent>> {
    step_table(GOAL_MACHINE, GOAL_EDGES, goal_id, from, event)
}

pub fn step_quest(
    quest_id: impl Into<String>,
    from: QuestState,
    event: QuestEvent,
) -> Result<(QuestState, Transition), IllegalTransition<QuestState, QuestEvent>> {
    step_table(QUEST_MACHINE, QUEST_EDGES, quest_id, from, event)
}

pub fn step_attempt(
    attempt_id: impl Into<String>,
    from: AttemptState,
    event: AttemptEvent,
) -> Result<(AttemptState, Transition), IllegalTransition<AttemptState, AttemptEvent>> {
    step_table(ATTEMPT_MACHINE, ATTEMPT_EDGES, attempt_id, from, event)
}

/// D7 guard: a recurrent quest re-arms only when its parent goal is still Active and it just Settled.
pub const fn can_rearm_recurrent(goal: GoalStatus, quest: QuestState) -> bool {
    matches!((goal, quest), (GoalStatus::Active, QuestState::Settled))
}
