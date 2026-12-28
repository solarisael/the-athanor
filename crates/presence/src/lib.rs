//! Plan a turn from the authenticated room and supplied evidence. No ambient session.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::string::String;
use hearth_ids::RoomKey;
use protocol::RecallHit;

pub mod anamnesis;
mod frame;
pub mod lessons;
pub mod recall;
pub mod routing;

pub use frame::{Capability, FamiliarLesson, LessonCard, Material, PresenceFrame, Role, Viewport};
pub use recall::{Mode, RecallProfile};

// Dispatch checks this against Origami at the boundary where both crates are available.
pub const PRESENCE_MAX_CLOSE_BODY_BYTES: usize = 65_536;

/// Never truncate a handoff: a clipped body would silently change the record.
pub fn close_body(body: &str) -> Result<&str, &'static str> {
    if body.trim().is_empty() {
        return Err("empty Presence handoff");
    }
    if body.len() > PRESENCE_MAX_CLOSE_BODY_BYTES {
        return Err("Presence handoff exceeds the Paper Boat byte limit");
    }

    Ok(body)
}

/// Redacted archive evidence, not a remembered fact or an instruction.
pub struct PastTurn {
    pub seq: u64,
    pub excerpt: String,
}

/// PrepareContext carries a room, not an operator card or a list of grants.
pub fn prepare(
    room: &RoomKey,
    query: &str,
    hits: &[RecallHit],
    past: &[PastTurn],
    max_bytes: usize,
) -> String {
    prepare_plan(
        room,
        &RecallProfile::default().plan(query),
        hits,
        past,
        &[],
        max_bytes,
    )
}

pub fn prepare_plan(
    room: &RoomKey,
    plan: &recall::Plan<'_>,
    hits: &[RecallHit],
    past: &[PastTurn],
    cards: &[LessonCard],
    max_bytes: usize,
) -> String {
    let viewport = Viewport {
        max_bytes,
        max_tokens: usize::MAX,
    };

    PresenceFrame::room(room).render(plan, hits, past, cards, viewport)
}
