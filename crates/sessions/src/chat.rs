use crate::Result;
use hearth::machines::{
    Transition,
    chat_say::{self, SayEvent, SayPhase},
};
use hearth_ids::UuidLower;
use portable::Registry;
use protocol::{Failure, FailureClass, commands::runtime::ChatSay};
use tokio::time::{Duration, Instant, timeout_at};

/// One delivery attempt. Only Hearth may advance the phase; retain failed
/// attempts' edges for the same audit path as successful deliveries.
pub struct SayTurn {
    id: UuidLower,
    phase: SayPhase,
    transitions: Vec<Transition>,
}

impl SayTurn {
    pub fn new(id: UuidLower) -> Self {
        Self {
            id,
            phase: SayPhase::Queued,
            transitions: Vec::with_capacity(3),
        }
    }

    pub fn phase(&self) -> SayPhase {
        self.phase
    }

    pub fn into_transitions(self) -> Vec<Transition> {
        self.transitions
    }

    /// A portable inbox has no stream. Bound admission, then await the real
    /// write result: dropping an admitted write could report a false timeout.
    pub(super) async fn dispatch(
        &mut self,
        registry: &Registry,
        cmd: &ChatSay,
        timeout: Duration,
    ) -> Result<()> {
        self.advance(SayEvent::Dispatch)?;
        let outcome = match Instant::now().checked_add(timeout) {
            Some(deadline) => registry.deliver_until(cmd, deadline).await,
            None => Err(Failure::new(
                FailureClass::Configuration,
                "delivery_timeout",
                "sessions",
                "Delivery deadline out of range",
            )),
        };

        self.finish(outcome)
    }

    /// Drive a streaming recipient from its first activity until settlement.
    /// The completion future must be cancellation-safe: it is dropped at the deadline.
    pub async fn stream_until(
        &mut self,
        deadline: Instant,
        completion: impl Future<Output = Result<()>>,
    ) -> Result<()> {
        self.advance(SayEvent::Dispatch)?;
        self.advance(SayEvent::BeginStream)?;

        let outcome = match timeout_at(deadline, completion).await {
            Ok(result) if Instant::now() < deadline => result,
            _ => Err(Failure::new(
                FailureClass::Timeout,
                "chat_timeout",
                "sessions",
                "Chat stream timed out",
            )),
        };

        self.finish(outcome)
    }

    fn finish(&mut self, outcome: Result<()>) -> Result<()> {
        let event = match &outcome {
            Ok(()) => SayEvent::Settle,
            Err(error) if error.class() == FailureClass::Timeout => SayEvent::Timeout,
            Err(_) => SayEvent::Refuse,
        };

        self.advance(event)?;
        outcome
    }

    fn advance(&mut self, event: SayEvent) -> Result<()> {
        let (phase, change) =
            chat_say::step(self.id.to_string(), self.phase, event).map_err(|error| {
                Failure::new(
                    FailureClass::IllegalTransition,
                    "chat_transition",
                    "sessions",
                    error.to_string(),
                )
            })?;

        self.phase = phase;
        self.transitions.push(change);
        Ok(())
    }
}
