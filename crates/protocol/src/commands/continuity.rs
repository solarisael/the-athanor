//! Room continuity: paper boats, the Anamnesis Cabinet, and memory threads.

use crate::commands::research::OrihonEntry;
use hearth_ids::{
    CalendarDate, CommonsOrRoomKey, HarnessSession, NonEmptyText, OperatorKey, PositiveId,
    Rfc3339Timestamp, RoomKey,
};
use serde::{Deserialize, Serialize};
use std::num::{NonZeroU16, NonZeroU32};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    AnamnesisRead {
        mode: AnamnesisMode,
        /// Required when `mode` is `consult`.
        #[serde(default)]
        query: Option<NonEmptyText<512>>,
        /// Drawers returned; 10 when absent.
        #[serde(default)]
        limit: Option<NonZeroU16>,
    },
    AnamnesisWrite(AnamnesisWrite),
    ThreadMemories {
        thread: NonEmptyText<512>,
        memory_ids: Vec<PositiveId>,
    },
    UnthreadMemories {
        thread: NonEmptyText<512>,
        reason: NonEmptyText<500>,
        memory_ids: Vec<PositiveId>,
    },
    Wake {
        /// The calling session. Its own turns stay out of `recent`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<HarnessSession>,
    },
    /// The body is also bounded to 65,536 UTF-8 bytes.
    Sleep {
        body: NonEmptyText<65_536>,
    },
}

impl Command {
    pub const fn receipt_operation(&self) -> Option<&'static str> {
        match self {
            Self::AnamnesisRead { .. } | Self::Wake { .. } => None,
            Self::AnamnesisWrite(_) => Some("anamnesis_write"),
            Self::ThreadMemories { .. } => Some("thread_memories"),
            Self::UnthreadMemories { .. } => Some("unthread_memories"),
            Self::Sleep { .. } => Some("sleep"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnamnesisMode {
    Wake,
    Consult,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnamnesisKind {
    Pillar,
    Cycle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnamnesisFidelity {
    Record,
    RawMaterial,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnamnesisActivation {
    Wake,
    Fork,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum AnamnesisWrite {
    Add(Box<AnamnesisDrawer>),
    AppendRep(AnamnesisAppend),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnamnesisDrawer {
    pub title: NonEmptyText<240>,
    pub kind: AnamnesisKind,
    pub fidelity: AnamnesisFidelity,
    pub activation: AnamnesisActivation,
    #[serde(default)]
    pub dormant: bool,
    pub ramp: NonEmptyText<16_384>,
    #[serde(default)]
    pub shape: Option<NonEmptyText<16_384>>,
    #[serde(default)]
    pub counsel: Option<NonEmptyText<16_384>>,
    #[serde(default)]
    pub peak: Option<NonEmptyText<16_384>>,
    #[serde(default)]
    pub beginning: Option<NonEmptyText<16_384>>,
    #[serde(default)]
    pub verify_note: Option<NonEmptyText<16_384>>,
    #[serde(default)]
    pub canon: Vec<NonEmptyText<1_024>>,
    #[serde(default)]
    pub source_paths: Vec<NonEmptyText<1_024>>,
    #[serde(default)]
    pub tags: Vec<NonEmptyText<1_024>>,
    #[serde(default)]
    pub allow_empty_cycle: bool,
    #[serde(default)]
    pub seed_rep: Option<AnamnesisRep>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnamnesisAppend {
    /// Exact title of a cycle in this room.
    pub title: NonEmptyText<240>,
    pub rep: AnamnesisRep,
    pub source_paths: Vec<NonEmptyText<1_024>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnamnesisRep {
    pub number: NonZeroU32,
    #[serde(default)]
    pub occurred_on: Option<CalendarDate>,
    pub how_it_went: NonEmptyText<4_096>,
    pub portal_pull: NonEmptyText<4_096>,
    pub lighter: NonEmptyText<4_096>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Reply {
    AnamnesisRead {
        entries: Vec<AnamnesisEntry>,
        /// Wake cycles withheld because they carry no verification note.
        unverifiable: Vec<PositiveId>,
        /// Matching drawers outside the row or wake byte limit.
        #[serde(default)]
        omitted_drawers: usize,
        /// Verification warnings outside the same limits, not eligible drawers.
        #[serde(default)]
        omitted_unverifiable: usize,
    },
    AnamnesisWrite {
        drawer_id: PositiveId,
        title: String,
        rep_number: Option<NonZeroU32>,
    },
    ThreadMemories {
        thread: String,
        memories: Vec<ThreadedMemory>,
    },
    UnthreadMemories {
        thread: String,
        reason: String,
        memories: Vec<UnthreadedMemory>,
    },
    Wake {
        boat: Option<Boat>,
        /// Memories written after the boat, newest first.
        unboated: Vec<UnboatedMemory>,
        unboated_truncated: bool,
        /// Excerpts of turns newer than the boat, oldest first.
        #[serde(default)]
        recent: Vec<OrihonEntry>,
    },
    Sleep {
        memory_id: PositiveId,
        outbox_id: PositiveId,
        source_path: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnamnesisEntry {
    pub id: PositiveId,
    pub owner: CommonsOrRoomKey,
    pub kind: AnamnesisKind,
    pub fidelity: AnamnesisFidelity,
    pub activation: AnamnesisActivation,
    pub active: bool,
    pub title: String,
    pub ramp: String,
    pub shape: Option<String>,
    pub counsel: Option<String>,
    pub peak: Option<String>,
    pub beginning: Option<String>,
    pub verify_note: Option<String>,
    pub canon: Vec<String>,
    pub source_paths: Vec<String>,
    pub tags: Vec<String>,
    /// The newest three repetitions, oldest first.
    pub reps: Vec<AnamnesisEntryRep>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnamnesisEntryRep {
    pub number: NonZeroU32,
    pub occurred_on: Option<CalendarDate>,
    pub how_it_went: String,
    pub portal_pull: String,
    pub lighter: String,
    pub source_path: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThreadedMemory {
    pub id: PositiveId,
    pub title: String,
    pub already_member: bool,
    /// The predecessor this call linked the memory to.
    pub linked_after: Option<PositiveId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnthreadedMemory {
    pub id: PositiveId,
    pub title: String,
    pub was_member: bool,
    /// The predecessor the successors now continue from.
    pub relinked_to: Option<PositiveId>,
    pub relinked_successors: Vec<PositiveId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Boat {
    pub id: PositiveId,
    pub room: RoomKey,
    pub title: String,
    pub body: String,
    pub event_date: Option<CalendarDate>,
    pub created_at: Rfc3339Timestamp,
    pub source_path: String,
    /// The operator bound to the room when the boat was cast.
    pub operator: Option<OperatorKey>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnboatedMemory {
    pub id: PositiveId,
    pub title: String,
    pub event_date: Option<CalendarDate>,
    pub created_at: Rfc3339Timestamp,
}
