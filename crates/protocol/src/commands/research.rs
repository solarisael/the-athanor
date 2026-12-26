//! GIGA candidate work and room-scoped Orihon archives.
use hearth::machines::{
    giga::GigaReviewState,
    orihon::{OrihonMode, OrihonViewMode},
};
use hearth_ids::{
    LessonTag, NonEmptyText, PositiveId, Rfc3339Timestamp, Sha256Hex, Slug, TurnOrigin,
};
use serde::{Deserialize, Serialize};
use std::num::{NonZeroU16, NonZeroU32};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    GigaCandidateList {
        #[serde(default)]
        state: Option<GigaReviewState>,
        /// Return candidates older than this ID.
        #[serde(default)]
        before: Option<PositiveId>,
        #[serde(default)]
        limit: Option<NonZeroU16>,
    },
    GigaHealth {},
    GigaQueueMaintenance {
        operation: QueueOperation,
        #[serde(default)]
        limit: Option<NonZeroU16>,
    },
    GigaPromote {
        candidate_id: PositiveId,
        #[serde(default)]
        note: Option<NonEmptyText<2_048>>,
        target: PromotionTarget,
    },
    OrihonRead(OrihonRead),
    OrihonStatus {},
    OrihonRecord {
        text: NonEmptyText<65_536>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        book_id: Option<NonEmptyText<128>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retain: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin: Option<TurnOrigin>,
    },
    OrihonFoldView {
        budget_bytes: NonZeroU32,
        target_bytes: NonZeroU32,
        tail_units: NonZeroU16,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        book_id: Option<NonEmptyText<128>>,
    },
    TaskOrihonSweep {},
    FamiliarPropose(FamiliarProposal),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FamiliarProposal {
    pub familiar_id: NonEmptyText<128>,
    pub book_id: NonEmptyText<128>,
    pub summary: NonEmptyText<1_800>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<Slug>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<NonEmptyText<4_096>>,
}

/// Only finished events without candidates are eligible for purging.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueOperation {
    Check,
    Purge,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PromotionTarget {
    Memory {
        title: NonEmptyText<240>,
        body: NonEmptyText<65_536>,
    },
    CodingLesson {
        slug: Slug,
        title: NonEmptyText<200>,
        body: NonEmptyText<16_384>,
        #[serde(default)]
        tags: Vec<LessonTag>,
    },
    ProjectLesson {
        project: Slug,
        slug: Slug,
        title: NonEmptyText<200>,
        body: NonEmptyText<16_384>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum OrihonRead {
    Search {
        query: NonEmptyText<512>,
        #[serde(default)]
        limit: Option<NonZeroU16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        book_id: Option<NonEmptyText<128>>,
    },
    /// Original units from `start`, in sequence order.
    Range {
        start: u64,
        #[serde(default)]
        limit: Option<NonZeroU16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        book_id: Option<NonEmptyText<128>>,
    },
    /// Open one fold into its two children, or a leaf into its original unit.
    Unfold {
        level: u8,
        first: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        book_id: Option<NonEmptyText<128>>,
    },
    /// The largest available folds covering `start..end`, with originals where no fold exists.
    View {
        #[serde(default)]
        start: u64,
        #[serde(default)]
        end: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        book_id: Option<NonEmptyText<128>>,
    },
    /// The newest turns, oldest first, optionally from one harness or session only.
    Recent {
        #[serde(default)]
        limit: Option<NonZeroU16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        harness: Option<Slug>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        harness_session_id: Option<NonEmptyText<256>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        book_id: Option<NonEmptyText<128>>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Reply {
    GigaCandidateList {
        candidates: Vec<GigaCandidate>,
    },
    GigaHealth {
        backlog: i64,
        dead_letter: i64,
        failure_streak: i64,
        oldest_age_secs: Option<i64>,
    },
    GigaQueueMaintenance {
        eligible: Vec<i64>,
        deleted: u64,
    },
    GigaPromote {
        candidate_id: PositiveId,
        record: PromotedRecord,
    },
    OrihonStatus {
        mode: OrihonMode,
        /// When capture was last switched on. Turns finished before it were never meant for the archive.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<Rfc3339Timestamp>,
    },
    OrihonRecord {
        seq: u64,
        digest: Sha256Hex,
        folded_nodes: u32,
        /// The archive already held this turn. `seq` and `digest` describe the stored page.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        replayed: bool,
    },
    OrihonFoldView {
        view_mode: OrihonViewMode,
        end: u64,
        cut: u64,
        prefix: String,
        tail: Vec<OrihonEntry>,
        folded_spans: Vec<OrihonSpan>,
        transitions: u32,
    },
    OrihonRead {
        entries: Vec<OrihonEntry>,
        /// First sequence not yet archived.
        end: u64,
        /// Resume from this sequence when the page stopped early.
        next: Option<u64>,
    },
    TaskOrihonSweep {
        swept: u64,
    },
    FamiliarPropose {
        candidate_id: PositiveId,
        remaining_for_book: u8,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrihonSpan {
    pub level: u8,
    pub first: u64,
    pub last: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GigaCandidate {
    pub candidate_id: i64,
    pub event_id: Option<i64>,
    pub summary: String,
    pub proof_ids: Vec<String>,
    pub state: GigaReviewState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PromotedRecord {
    Memory { id: PositiveId },
    Lesson { id: PositiveId },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum OrihonEntry {
    Unit {
        seq: u64,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin: Option<TurnOrigin>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recorded_at: Option<Rfc3339Timestamp>,
    },
    Fold {
        level: u8,
        first: u64,
        last: u64,
        text: String,
    },
}

impl Command {
    pub const fn receipt_operation(&self) -> Option<&'static str> {
        match self {
            Self::GigaPromote { .. } => Some("giga_promote"),
            Self::OrihonRecord { .. } => Some("orihon_record"),
            Self::GigaQueueMaintenance {
                operation: QueueOperation::Purge,
                ..
            } => Some("giga_queue_maintenance"),
            _ => None,
        }
    }
}
