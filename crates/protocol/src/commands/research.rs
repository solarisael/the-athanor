//! GIGA candidate work and Orihon archive reads.
use hearth::machines::giga::GigaReviewState;
use hearth_ids::{NonEmptyText, PositiveId, Slug};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU16;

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
        tags: Vec<Slug>,
    },
    ProjectLesson {
        project: Slug,
        slug: Slug,
        title: NonEmptyText<200>,
        body: NonEmptyText<16_384>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum OrihonRead {
    /// Original units from `start`, in sequence order.
    Range {
        start: u64,
        #[serde(default)]
        limit: Option<NonZeroU16>,
    },
    /// Open one fold into its two children, or a leaf into its original unit.
    Unfold { level: u8, first: u64 },
    /// The largest available folds covering `start..end`, with originals where no fold exists.
    View {
        #[serde(default)]
        start: u64,
        #[serde(default)]
        end: Option<u64>,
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
    OrihonRead {
        entries: Vec<OrihonEntry>,
        /// First sequence not yet archived.
        end: u64,
        /// Resume from this sequence when the page stopped early.
        next: Option<u64>,
    },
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
            Self::GigaQueueMaintenance {
                operation: QueueOperation::Purge,
                ..
            } => Some("giga_queue_maintenance"),
            _ => None,
        }
    }
}
