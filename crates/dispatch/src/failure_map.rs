//! Only static diagnostics leave the House. Failure::new applies protocol redaction;
//! even a redacted SQL error could still expose row contents or query text.
use protocol::{Failure, FailureClass};

pub(crate) use dispatch_context::{akasha, inactive_spirit, refuse, sql, storage};

pub(crate) fn illegal(_: impl std::fmt::Debug) -> Failure {
    refuse(
        FailureClass::IllegalTransition,
        "invalid_transition",
        "This event cannot follow the current state",
    )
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
