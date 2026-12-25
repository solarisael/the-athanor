//! Only static diagnostics leave the House. Failure::new applies protocol redaction;
//! even a redacted SQL error could still expose row contents or query text.
use protocol::{Failure, FailureClass};

#[track_caller]
pub(crate) fn refuse(class: FailureClass, code: &'static str, message: &'static str) -> Failure {
    Failure::new(class, code, "dispatch", message)
}

pub(crate) fn inactive_spirit() -> Failure {
    refuse(
        FailureClass::Forbidden,
        "active_spirit_required",
        "This operator has no active spirit in the room.",
    )
}

#[track_caller]
pub(crate) fn storage(_: impl std::fmt::Debug) -> Failure {
    refuse(
        FailureClass::Internal,
        "storage_failed",
        "House storage operation failed",
    )
}

pub(crate) fn illegal(_: impl std::fmt::Debug) -> Failure {
    refuse(
        FailureClass::IllegalTransition,
        "invalid_transition",
        "This event cannot follow the current state",
    )
}

pub(crate) fn sql(error: sqlx::Error) -> Failure {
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

pub(crate) fn akasha(error: akasha::Error) -> Failure {
    match error {
        akasha::Error::Sql(e) => sql(e),
        akasha::Error::Refused(reason) => {
            refuse(FailureClass::NotPermitted, "akasha_refused", reason)
        }
        other => storage(other),
    }
}

pub(crate) fn vault(error: vault::Error) -> Failure {
    use vault::Error;
    match error {
        Error::Instance(_) | Error::Swarm(_) | Error::Disposed => illegal(error),
        Error::UnknownWorker => refuse(
            FailureClass::NotFound,
            "unknown_worker",
            "Worker is not bound in this room",
        ),
        Error::InvalidNote => refuse(
            FailureClass::InvalidInput,
            "invalid_note",
            "Vault note title or body is invalid",
        ),
        other => storage(other),
    }
}

pub(crate) fn worker(error: worker_store::Error) -> Failure {
    match error {
        worker_store::Error::Storage(e) => sql(e),
        worker_store::Error::IllegalTransition => illegal(error),
        worker_store::Error::InvalidState => storage(error),
    }
}

pub(crate) fn recording(error: recording::Error) -> Failure {
    match error {
        recording::Error::IllegalTransition => illegal(error),
        other => storage(other),
    }
}
