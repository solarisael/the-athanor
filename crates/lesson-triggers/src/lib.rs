//! Compile lesson conditions and match them against supplied text, without I/O.

mod eval;
mod spec;
mod stage;

pub use eval::{Match, Outcome, Surface, language_keys, language_slug};
pub use spec::{CompiledTrigger, TriggerScope, TriggerSpec, Urgency};
