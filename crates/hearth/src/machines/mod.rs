//! Declarative, table-driven finite state machines for every long-lived House entity.
//!
//! Contract: every state and event implements `StateAtom` with one canonical name table.
//! Every machine publishes `EDGES` as data so illegal moves are unrepresentable and every
//! non-terminal state can be proven to have an exit.

pub mod authority;
pub mod chat_say;
pub mod docket;
pub mod giga;
pub mod hallway_knock;
pub mod install;
pub mod keeper_and_crane;
pub mod knock_turn;
pub mod orihon;
pub mod restart;
pub mod spells;
pub mod spirits;
pub mod worker_lifecycle;

use std::fmt;

/// One auditable move a machine made, for `insula.transitions`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transition {
    pub machine: &'static str,
    pub subject_id: String,
    pub from: &'static str,
    pub event: &'static str,
    pub to: &'static str,
}

/// Refusal returned when `(from, event)` is not in the machine's legal transition table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IllegalTransition<S, E> {
    pub machine: &'static str,
    pub from: S,
    pub event: E,
}

impl<S: StateAtom, E: StateAtom> fmt::Display for IllegalTransition<S, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "illegal transition in {}: {} --({})--> ?",
            self.machine,
            self.from.as_str(),
            self.event.as_str()
        )
    }
}

impl<S: StateAtom + fmt::Debug, E: StateAtom + fmt::Debug> std::error::Error
    for IllegalTransition<S, E>
{
}

/// Canonical string-mapped state or event atom (single source of truth for SQL/wire/telemetry).
pub trait StateAtom: Copy + Eq + 'static {
    const NAMES: &'static [(Self, &'static str)];

    fn as_str(self) -> &'static str {
        Self::NAMES
            .iter()
            .find(|(atom, _)| *atom == self)
            .map_or("unknown", |(_, name)| *name)
    }

    fn parse(raw: &str) -> Option<Self> {
        Self::NAMES
            .iter()
            .find(|(_, name)| *name == raw)
            .map(|(atom, _)| *atom)
    }
}

/// Apply one transition from a declarative `(From, Event, To)` table.
pub fn step_table<S: StateAtom, E: StateAtom>(
    machine: &'static str,
    edges: &[(S, E, S)],
    subject_id: impl Into<String>,
    from: S,
    event: E,
) -> Result<(S, Transition), IllegalTransition<S, E>> {
    let (_, _, to) = edges
        .iter()
        .copied()
        .find(|(f, e, _)| *f == from && *e == event)
        .ok_or(IllegalTransition { machine, from, event })?;

    Ok((
        to,
        Transition {
            machine,
            subject_id: subject_id.into(),
            from: from.as_str(),
            event: event.as_str(),
            to: to.as_str(),
        },
    ))
}

/// Check whether a state has any outgoing edge in `edges` (terminal states have none).
pub fn is_terminal<S: StateAtom, E: StateAtom>(edges: &[(S, E, S)], state: S) -> bool {
    !edges.iter().any(|(from, _, _)| *from == state)
}
