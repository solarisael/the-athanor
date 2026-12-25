//! Compile lesson conditions and match them against supplied text, without I/O.

mod eval;
mod spec;

pub use eval::{Match, Outcome, Surface, language_slug};
pub use spec::{CompiledTrigger, TriggerScope, TriggerSpec, Urgency};
