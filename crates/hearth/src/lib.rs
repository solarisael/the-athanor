//! The Athanor's pure domain core: all 12 explicit House state machines.
//!
//! Strictly I/O-free, clock-free, SQL-free, and JSON-free.
//! Every machine owns its states, legal edges, and Insula transition records.

pub mod machines;

pub use hearth_ids as ids;
pub use machines::{IllegalTransition, StateAtom, Transition};
