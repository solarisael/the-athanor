//! Spirit room lifecycle (`docs/state-machines/spirits.md`) + canonical room-scoped table registry.

use super::{IllegalTransition, StateAtom, Transition, step_table};
use serde::{Deserialize, Serialize};

pub const MACHINE: &str = "spirit_lifecycle";

/// Single authoritative list of every room-scoped table in `substrate/schema_v1.sql`.
/// Verified against `pg_constraint` FKs by `verify_schema_v1.sh`.
pub const ROOM_SCOPED_TABLES: &[&str] = &[
    "spirit_texts",
    "room_settings",
    "memories",
    "design_documents",
    "hallway_knocks",
    "crane_outbox",
    "giga_events",
    "giga_candidates",
    "docket_quests",
    "docket_attempts",
    "restart_intents",
    "worker_swarms",
    "worker_notebooks",
    "spell_casts",
    "orihon_units",
    "orihon_nodes",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpiritLifecycle {
    Active,
    Retired,
}

impl StateAtom for SpiritLifecycle {
    const NAMES: &'static [(Self, &'static str)] =
        &[(Self::Active, "active"), (Self::Retired, "retired")];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpiritEvent {
    Retire,
    Reopen,
}

impl StateAtom for SpiritEvent {
    const NAMES: &'static [(Self, &'static str)] =
        &[(Self::Retire, "retire"), (Self::Reopen, "reopen")];
}

pub const EDGES: &[(SpiritLifecycle, SpiritEvent, SpiritLifecycle)] = &[
    (SpiritLifecycle::Active, SpiritEvent::Retire, SpiritLifecycle::Retired),
    (SpiritLifecycle::Retired, SpiritEvent::Reopen, SpiritLifecycle::Active),
];

pub fn step(
    room: impl Into<String>,
    from: SpiritLifecycle,
    event: SpiritEvent,
) -> Result<(SpiritLifecycle, Transition), IllegalTransition<SpiritLifecycle, SpiritEvent>> {
    step_table(MACHINE, EDGES, room, from, event)
}
