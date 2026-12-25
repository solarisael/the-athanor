//! PostgreSQL owns the intent; Hearth decides every state change. The Host owns
//! process supervision and supplies authenticated identities, never wire claims.

use chrono::{DateTime, Utc};
use hearth::machines::restart::RestartState as State;
use hearth_ids::{NonEmptyText, RoomKey};
use uuid::Uuid;

mod auth;
mod state;
mod store;

pub use auth::{Capability, provision_capability};
pub use store::{active_for_workspace, advance, install, preflight, request, status};

#[derive(Debug)]
pub enum Error {
    Database(sqlx::Error),
    Unauthorized,
    Missing,
    IllegalTransition,
    InvalidStoredState,
    Deadline,
    WorkspaceBusy,
    Storm,
    StaleAttempt,
}

impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Database(_) => f.write_str("restart database operation failed"),
            other => write!(f, "restart refused: {other:?}"),
        }
    }
}
impl std::error::Error for Error {}

/// Exact Host-authenticated scope; a session ID alone does not identify a process.
#[derive(Clone, Copy)]
pub struct Session<'a> {
    pub room: &'a RoomKey,
    pub workspace: &'a NonEmptyText<4096>,
    pub session: &'a NonEmptyText<256>,
    pub instance: &'a NonEmptyText<256>,
}

#[derive(Clone, Copy)]
pub struct Keeper<'a> {
    pub workspace: &'a NonEmptyText<4096>,
    pub capability: &'a str,
}

#[derive(Clone, Copy)]
pub struct Lease<'a> {
    pub keeper: Keeper<'a>,
    pub epoch: i64,
    pub token: &'a str,
}

#[derive(Clone, Copy)]
pub enum Move<'a> {
    Arm {
        caller: Session<'a>,
        capability: &'a str,
    },
    Claim(Keeper<'a>),
    Relaunch {
        lease: Lease<'a>,
        previous_attempt: i32,
    },
    Verify {
        caller: Session<'a>,
        capability: &'a str,
        epoch: i64,
        attempt: i32,
        proof: &'a str,
    },
    Cancel {
        caller: Session<'a>,
        capability: &'a str,
    },
    /// Attempt zero covers a claim that has not launched yet.
    Fail {
        lease: Lease<'a>,
        attempt: i32,
    },
    Expire(Keeper<'a>),
}

pub struct Receipt {
    pub intent_id: Uuid,
    /// Includes a previous occupant expired by this request, if any.
    pub transition: Option<hearth::Transition>,
    pub state: State,
    pub claim_epoch: i64,
    pub attempt: i32,
    pub deadline: DateTime<Utc>,
}

/// Only the committed claim or launch returns its bearer. Never log this value.
pub enum Issued {
    None,
    Lease(String),
    SuccessorProof(String),
}

pub struct Outcome {
    pub receipt: Receipt,
    pub issued: Issued,
}
