//! Shared authority and receipt boundary for PostgreSQL organ calls.
mod embeddings;

use chrono::Utc;
pub use embeddings::Embeddings;
use hearth::Transition;
use hearth_ids::{OperatorKey, RoomKey};
use protocol::{ClientEnvelope, Failure, FailureClass};
use sqlx::PgPool;

#[derive(Clone)]
pub struct RoomIdentity {
    pub room: RoomKey,
    pub operator: Option<OperatorKey>,
}

/// A missing wire operator never changes the authority attached by the host.
pub fn validate(identity: &RoomIdentity, frame: &ClientEnvelope) -> Result<(), Failure> {
    let meta = &frame.meta;
    if frame.version != protocol::PROTOCOL_VERSION {
        return Err(refuse(
            FailureClass::InvalidInput,
            "unsupported_version",
            "Unsupported House protocol version",
        ));
    }
    if meta.room != identity.room || (meta.operator.is_some() && meta.operator != identity.operator)
    {
        return Err(refuse(
            FailureClass::Forbidden,
            "identity_mismatch",
            "Command does not belong to this room and operator",
        ));
    }
    if meta.max_hops == 0 {
        return Err(refuse(
            FailureClass::PreconditionFailed,
            "hop_limit",
            "Command hop limit reached",
        ));
    }
    if meta
        .expires_at
        .is_some_and(|expiry| expiry.as_utc() <= Utc::now())
    {
        return Err(refuse(
            FailureClass::Timeout,
            "expired",
            "Command has expired",
        ));
    }
    Ok(())
}

pub struct Context<'a> {
    pub pool: &'a PgPool,
    pub actor: &'a akasha::Actor,
    pub house_id: &'a hearth_ids::Slug,
    pub insula: &'a insula::Insula,
    pub frame: &'a ClientEnvelope,
}

impl Context<'_> {
    pub async fn record(&self, changes: &[Transition]) -> Result<(), Failure> {
        record(self.insula, changes).await
    }
}

pub async fn record(insula: &insula::Insula, changes: &[Transition]) -> Result<(), Failure> {
    for change in changes {
        insula
            .record_transition(change, Utc::now())
            .await
            .map_err(|_| {
                refuse(
                    FailureClass::OutcomeUnknown,
                    "telemetry_failed",
                    "Action taken but Insula could not confirm recording",
                )
            })?;
    }
    Ok(())
}

/// Failure::new redacts secrets. Never pass SQL text or row contents to the wire.
#[track_caller]
pub fn refuse(class: FailureClass, code: &'static str, message: &'static str) -> Failure {
    Failure::new(class, code, "dispatch", message)
}

/// A fence binds room and operator for the lifetime of the caller's transaction.
pub async fn require_active_spirit(
    db: impl sqlx::Executor<'_, Database = sqlx::Postgres>,
    actor: &akasha::Actor,
    lock: bool,
) -> Result<(), Failure> {
    use hearth::{StateAtom, machines::spirits::SpiritLifecycle};
    let statement = if lock {
        "SELECT 1 FROM spirits WHERE room=$1 AND operator_key=$2 AND status=$3 FOR SHARE"
    } else {
        "SELECT 1 FROM spirits WHERE room=$1 AND operator_key=$2 AND status=$3"
    };
    sqlx::query(statement)
        .bind(actor.room.as_str())
        .bind(actor.operator.as_str())
        .bind(SpiritLifecycle::Active.as_str())
        .fetch_optional(db)
        .await
        .map_err(sql)?
        .ok_or_else(inactive_spirit)?;
    Ok(())
}

pub fn inactive_spirit() -> Failure {
    refuse(
        FailureClass::Forbidden,
        "active_spirit_required",
        "This operator has no active spirit in the room.",
    )
}

#[track_caller]
pub fn storage<T>(_: T) -> Failure {
    refuse(
        FailureClass::Internal,
        "storage_failed",
        "House storage operation failed",
    )
}

pub fn sql(error: sqlx::Error) -> Failure {
    match error {
        sqlx::Error::RowNotFound => refuse(
            FailureClass::NotFound,
            "record_absent",
            "Record not available in this room",
        ),
        sqlx::Error::Database(e) if e.is_unique_violation() => refuse(
            FailureClass::Conflict,
            "record_exists",
            "Record already exists",
        ),
        sqlx::Error::PoolClosed | sqlx::Error::PoolTimedOut => refuse(
            FailureClass::Unavailable,
            "store_unavailable",
            "House storage unavailable",
        ),
        other => storage(other),
    }
}

pub fn akasha(error: akasha::Error) -> Failure {
    match error {
        akasha::Error::Sql(e) => sql(e),
        akasha::Error::Refused(reason) => {
            refuse(FailureClass::NotPermitted, "akasha_refused", reason)
        }
        other => storage(other),
    }
}
