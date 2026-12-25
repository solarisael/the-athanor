//! Unified authority lifecycle for Memories, Canon Entities, and Design Documents.
//! Strictly monotonic (`Active -> Superseded | Archived`): terminal states have zero exits,
//! preventing A<->B supersession cycles and accidental resurrection.

use super::{IllegalTransition, StateAtom, Transition, step_table};
use serde::{Deserialize, Serialize};

pub const MACHINE: &str = "record_authority";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordAuthority {
    Active,
    Superseded,
    Archived,
}

impl StateAtom for RecordAuthority {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Active, "active"),
        (Self::Superseded, "superseded"),
        (Self::Archived, "archived"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthorityEvent {
    Supersede,
    Archive,
}

impl StateAtom for AuthorityEvent {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Supersede, "supersede"),
        (Self::Archive, "archive"),
    ];
}

pub const EDGES: &[(RecordAuthority, AuthorityEvent, RecordAuthority)] = &[
    (RecordAuthority::Active, AuthorityEvent::Supersede, RecordAuthority::Superseded),
    (RecordAuthority::Active, AuthorityEvent::Archive, RecordAuthority::Archived),
];

pub fn step(
    record_id: impl Into<String>,
    from: RecordAuthority,
    event: AuthorityEvent,
) -> Result<(RecordAuthority, Transition), IllegalTransition<RecordAuthority, AuthorityEvent>> {
    step_table(MACHINE, EDGES, record_id, from, event)
}
