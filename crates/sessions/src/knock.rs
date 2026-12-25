//! Recipient observations and settlement acknowledgements can race. Keep the
//! two clocks separate; Hearth decides which settlement is still legal.

use crate::Result;
use hearth::machines::knock_turn::{
    KnockTurnAction as Action, KnockTurnPhase as Phase, plan_knock_turn,
};
use protocol::{Failure, FailureClass};
use tokio::time::Instant;

#[derive(Clone, Copy, Debug)]
pub enum KnockObservation {
    Delivered,
    TurnStarted,
    TurnEnded,
    StartSettled,
    CompletionSettled,
}

pub struct KnockTurn {
    state: State,
    expires_at: Instant,
}

#[derive(Clone, Copy)]
enum State {
    Undelivered,
    Delivered(Instant),
    DeliveredRunning(Instant),
    DeliveredEnded { delivered: Instant, ended: Instant },
    StartSettled(Instant),
    Running,
    Ended(Instant),
    Completed,
    Failed(hearth::machines::knock_turn::KnockTurnFailure),
}

impl KnockTurn {
    pub fn new(expires_at: Instant) -> Self {
        Self {
            state: State::Undelivered,
            expires_at,
        }
    }

    /// Poll after each observation and on timer ticks. A failure is terminal;
    /// `None` means the recipient has acknowledged completion.
    pub fn action(&mut self) -> Option<Action> {
        self.plan_at(Instant::now())
    }

    /// A late callback cannot skip a timeout by moving to a phase that no
    /// longer carries the expired clock. Return the outstanding failure instead.
    pub fn observe(&mut self, observation: KnockObservation) -> Result<Option<Action>> {
        let now = Instant::now();
        let current = self.plan_at(now);

        if let Some(Action::Fail { .. }) = current {
            return Ok(current);
        }

        self.state = self.state.observe(observation, now)?;
        Ok(self.plan_at(now))
    }

    fn plan_at(&mut self, now: Instant) -> Option<Action> {
        let elapsed = |at| now.duration_since(at).as_millis() as u64;
        let expires_in_ms = self.expires_at.saturating_duration_since(now).as_millis() as i64;
        let phase = match self.state {
            State::Undelivered => Phase::Undelivered {},
            State::Delivered(at) => Phase::DeliveredAwaitingStart {
                delivered_elapsed_ms: elapsed(at),
                expires_in_ms,
            },
            State::DeliveredRunning(at) => Phase::DeliveredRunning {
                delivered_elapsed_ms: elapsed(at),
                expires_in_ms,
            },
            State::DeliveredEnded { delivered, ended } => Phase::DeliveredEnded {
                delivered_elapsed_ms: elapsed(delivered),
                ended_elapsed_ms: elapsed(ended),
            },
            State::StartSettled(at) => Phase::StartSettled {
                delivered_elapsed_ms: elapsed(at),
                expires_in_ms,
            },
            State::Running => Phase::Running { expires_in_ms },
            State::Ended(at) => Phase::Ended {
                ended_elapsed_ms: elapsed(at),
            },
            State::Completed => return None,
            State::Failed(reason) => return Some(Action::Fail { reason }),
        };

        let action = plan_knock_turn(phase);

        if let Action::Fail { reason } = action {
            self.state = State::Failed(reason);
        }

        Some(action)
    }
}

impl State {
    fn observe(self, observation: KnockObservation, now: Instant) -> Result<Self> {
        use KnockObservation as O;

        let next = match (self, observation) {
            (Self::Undelivered, O::Delivered) => Self::Delivered(now),
            (Self::Delivered(at), O::TurnStarted) => Self::DeliveredRunning(at),
            (Self::Delivered(at), O::StartSettled) => Self::StartSettled(at),
            (Self::DeliveredRunning(_), O::StartSettled)
            | (Self::StartSettled(_), O::TurnStarted) => Self::Running,
            (Self::DeliveredRunning(delivered), O::TurnEnded) => Self::DeliveredEnded {
                delivered,
                ended: now,
            },
            (Self::DeliveredEnded { ended, .. }, O::StartSettled) => Self::Ended(ended),
            (Self::Running, O::TurnEnded) => Self::Ended(now),
            (Self::Ended(_), O::CompletionSettled) => Self::Completed,
            _ => {
                return Err(Failure::new(
                    FailureClass::IllegalTransition,
                    "knock_observation",
                    "sessions",
                    "Unexpected knock observation",
                ));
            }
        };

        Ok(next)
    }
}
