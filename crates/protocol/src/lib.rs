//! Strict wire protocol boundary for The Athanor.
//! Every inbound frame deserializes directly into validated `hearth-ids` and `hearth` domain types.

pub mod commands;
pub mod envelope;
pub mod failure;

pub use commands::ClientCommand;
pub use envelope::{ClientEnvelope, CommandMeta, EventMeta, PROTOCOL_VERSION};
pub use failure::{Failure, FailureClass, FailureHop, redact_secrets};
