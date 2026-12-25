//! Chat Say delivery lifecycle (`docs/state-machines/chat-say.md`).
//! Replaces GUI's 3 independent booleans and OMP's wedging doorman latches with explicit timeouts.

use super::{IllegalTransition, StateAtom, Transition, step_table};
use serde::{Deserialize, Serialize};

pub const MACHINE: &str = "chat_say";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SayPhase {
    Queued,
    Dispatched,
    Streaming,
    Settled,
    TimedOut,
    Refused,
}

impl StateAtom for SayPhase {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Queued, "queued"),
        (Self::Dispatched, "dispatched"),
        (Self::Streaming, "streaming"),
        (Self::Settled, "settled"),
        (Self::TimedOut, "timed_out"),
        (Self::Refused, "refused"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SayEvent {
    Dispatch,
    BeginStream,
    Settle,
    Timeout,
    Refuse,
}

impl StateAtom for SayEvent {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Dispatch, "dispatch"),
        (Self::BeginStream, "begin_stream"),
        (Self::Settle, "settle"),
        (Self::Timeout, "timeout"),
        (Self::Refuse, "refuse"),
    ];
}

pub const EDGES: &[(SayPhase, SayEvent, SayPhase)] = {
    use SayEvent as E;
    use SayPhase as S;
    &[
        (S::Queued, E::Dispatch, S::Dispatched),
        (S::Queued, E::Refuse, S::Refused),
        (S::Dispatched, E::BeginStream, S::Streaming),
        (S::Dispatched, E::Settle, S::Settled),
        (S::Dispatched, E::Timeout, S::TimedOut),
        (S::Dispatched, E::Refuse, S::Refused),
        (S::Streaming, E::Settle, S::Settled),
        (S::Streaming, E::Timeout, S::TimedOut),
        (S::Streaming, E::Refuse, S::Refused),
    ]
};

pub fn step(
    say_id: impl Into<String>,
    from: SayPhase,
    event: SayEvent,
) -> Result<(SayPhase, Transition), IllegalTransition<SayPhase, SayEvent>> {
    step_table(MACHINE, EDGES, say_id, from, event)
}
