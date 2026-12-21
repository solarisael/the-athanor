//! Pure domain rules shared by Athanor concerns.

/// Head of `substrate/migrations/`.
pub const SUBSTRATE_SCHEMA_VERSION: u32 = 51;

pub mod authority;
pub mod backup;
pub mod canon;
pub mod cluster;
pub mod context;
pub mod conversation;
pub mod error;
pub mod giga;
pub mod hallway;
pub mod lesson_triggers;
pub mod lineage;
pub mod machines;
pub mod operator;
pub mod orihon;
pub mod recall;
pub mod remember;
pub mod room;
pub mod spells;
pub mod triggers;
pub mod worker_lifecycle;

pub use authority::*;
pub use backup::*;
pub use canon::*;
pub use cluster::*;
pub use error::*;
pub use giga::*;
pub use operator::*;
pub use recall::*;
pub use remember::*;
pub use room::*;
