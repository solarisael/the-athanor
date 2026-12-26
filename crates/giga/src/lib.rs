//! GIGA's PostgreSQL queue, candidate review and bounded classification worker.
mod queue;
mod review;
mod worker;

use hearth::machines::{IllegalTransition, StateAtom};
use sqlx::PgPool;

pub use queue::{
    Capture, Claim, EventStatus, Lease, QueueHealth, Scope, Settlement, Source, SourceRole,
};
pub use review::{Candidate, CandidateDraft, MemoryWriter, Promotion, PromotionReceipt, Review};
pub use worker::{Classifier, ClassifierFailure, RecallReader, RoomWorker, RunOutcome};

/// `NonEmptyText` refuses every other control character. Captured text can hold them,
/// for example from pasted terminal output.
pub fn is_printable(c: char) -> bool {
    !c.is_control() || matches!(c, '\n' | '\r' | '\t')
}

#[derive(Debug)]
pub enum Error {
    InactiveSpirit,
    Storage(sqlx::Error),
    InvalidInput,
    CaptureConflict,
    NotFound,
    StaleLease,
    PromotionRequired,
    InvalidState,
    IllegalTransition {
        machine: &'static str,
        state: &'static str,
        event: &'static str,
    },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Storage(_) => f.write_str("GIGA PostgreSQL operation failed"),
            other => write!(f, "GIGA: {other:?}"),
        }
    }
}
impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Storage(error) => Some(error),
            _ => None,
        }
    }
}
impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        Self::Storage(error)
    }
}
impl<S: StateAtom, E: StateAtom> From<IllegalTransition<S, E>> for Error {
    fn from(error: IllegalTransition<S, E>) -> Self {
        Self::IllegalTransition {
            machine: error.machine,
            state: error.from.as_str(),
            event: error.event.as_str(),
        }
    }
}

pub struct Store {
    pool: PgPool,
}
impl Store {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Install GIGA's additive storage after schema v1, before starting workers.
    pub async fn install(&self) -> Result<(), Error> {
        sqlx::raw_sql(include_str!("../sql/install.sql"))
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
