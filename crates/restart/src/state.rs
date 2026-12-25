use crate::{Error, Move, Receipt, State};
use chrono::{DateTime, Utc};
use hearth::{
    Transition,
    machines::restart::{self, RestartEvent as Event},
};
use uuid::Uuid;

const ATTEMPT_LIMIT: i32 = 2;

pub(super) struct Change {
    pub state: State,
    pub transition: Option<Transition>,
}

pub(super) fn step(id: Uuid, state: State, event: Event) -> Result<Change, Error> {
    let (state, transition) =
        restart::step(id.to_string(), state, event).map_err(|_| Error::IllegalTransition)?;

    Ok(Change {
        state,
        transition: Some(transition),
    })
}

pub(super) fn next_state(
    row: &Receipt,
    action: Move<'_>,
    now: DateTime<Utc>,
) -> Result<Change, Error> {
    if matches!(action, Move::Expire(_)) != (now >= row.deadline) {
        return Err(Error::Deadline);
    }

    let event = match action {
        Move::Expire(_) => Event::Expire,
        Move::Fail { attempt, .. } if attempt != row.attempt => return Err(Error::StaleAttempt),
        Move::Fail { .. } | Move::Cancel { .. } => Event::Fail,
        Move::Arm { .. } => Event::ArmExit,
        Move::Claim(_) => Event::KeeperClaim,
        Move::Verify { .. } => Event::VerifySuccessor,
        Move::Relaunch {
            previous_attempt, ..
        } => return relaunch_state(row, previous_attempt),
    };

    step(row.intent_id, row.state, event)
}

fn relaunch_state(row: &Receipt, previous_attempt: i32) -> Result<Change, Error> {
    if row.attempt != previous_attempt {
        return Err(Error::StaleAttempt);
    }
    if row.state != State::Relaunching {
        return step(row.intent_id, row.state, Event::BeginRelaunch);
    }
    if row.attempt >= ATTEMPT_LIMIT {
        return step(row.intent_id, row.state, Event::Fail);
    }

    // Hearth has no self-edge: retry only rotates the existing launch proof.
    Ok(Change {
        state: row.state,
        transition: None,
    })
}

impl Move<'_> {
    pub(super) fn workspace(&self) -> &str {
        match self {
            Self::Arm { caller, .. }
            | Self::Cancel { caller, .. }
            | Self::Verify { caller, .. } => caller.workspace.as_str(),
            Self::Claim(keeper) | Self::Expire(keeper) => keeper.workspace.as_str(),
            Self::Relaunch { lease, .. } | Self::Fail { lease, .. } => {
                lease.keeper.workspace.as_str()
            }
        }
    }
}
