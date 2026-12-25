//! Docket reading and reporting doors. Leases and capabilities stay in the Host.

use hearth::machines::docket::{AcceptanceVerdict, AttemptState, QuestState};
use hearth_ids::{NonEmptyText, PositiveId, Rfc3339Timestamp, RoomKey, Sha256Hex};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU16;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    /// Page by passing the last returned `quest_id` as `after`.
    QuestBoard {
        /// Omitted means offered and claimed. An empty list means every state.
        #[serde(default = "open_states")]
        states: Vec<QuestState>,
        #[serde(default)]
        after: Option<PositiveId>,
        #[serde(default)]
        limit: Option<NonZeroU16>,
    },
    QuestEvidence(EvidenceQuery),
    QuestReport {
        quest_id: PositiveId,
        attempt_id: PositiveId,
        report: Report,
    },
}

/// Each evidence list has its own cursor. `limit` applies to every list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceQuery {
    pub quest_id: PositiveId,
    /// Selects whose verdicts to show. Omitted means the latest claim.
    #[serde(default)]
    pub attempt_id: Option<PositiveId>,
    #[serde(default)]
    pub after_attempt: Option<PositiveId>,
    #[serde(default)]
    pub after_item: Option<PositiveId>,
    #[serde(default)]
    pub after_progress: Option<PositiveId>,
    #[serde(default)]
    pub after_event: Option<PositiveId>,
    #[serde(default)]
    pub limit: Option<NonZeroU16>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Report {
    Progress {
        body: NonEmptyText<8_192>,
    },
    Submit {
        summary: NonEmptyText<8_192>,
    },
    SettleItem {
        item_id: PositiveId,
        verdict: AcceptanceVerdict,
    },
}

impl Command {
    pub const fn receipt_operation(&self) -> Option<&'static str> {
        match self {
            Self::QuestBoard { .. } | Self::QuestEvidence(_) => None,
            Self::QuestReport { .. } => Some("quest_report"),
        }
    }
}

fn open_states() -> Vec<QuestState> {
    vec![QuestState::Offered, QuestState::Claimed]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Reply {
    QuestBoard {
        quests: Vec<QuestEntry>,
    },
    QuestEvidence {
        quest: Box<QuestEntry>,
        attempts: Vec<AttemptEvidence>,
        items: Vec<ItemEvidence>,
        progress: Vec<ProgressEvidence>,
        events: Vec<QuestEventEntry>,
    },
    QuestReport {
        quest_id: PositiveId,
        attempt_id: PositiveId,
        outcome: ReportOutcome,
    },
}

/// Stored text is plain `String`: imported quests keep UUID slugs and long
/// receipts that the write bounds would refuse.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuestEntry {
    pub quest_id: i64,
    pub goal_id: i64,
    pub title: String,
    pub slug: String,
    /// The only room invited to claim, when the owner restricted the quest.
    pub room: Option<RoomKey>,
    pub state: QuestState,
    pub claim_epoch: i64,
    pub acceptance_digest: Option<Sha256Hex>,
    pub predecessor_id: Option<i64>,
    pub attempt: Option<AttemptHolder>,
    pub acceptance: AcceptanceTally,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttemptHolder {
    pub attempt_id: i64,
    pub room: RoomKey,
    pub state: AttemptState,
}

/// Verdict counts for the entry's attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcceptanceTally {
    pub met: i64,
    pub rejected: i64,
    pub not_applicable: i64,
    pub pending: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttemptEvidence {
    pub attempt_id: i64,
    pub room: RoomKey,
    pub state: AttemptState,
    pub summary: Option<String>,
    pub summary_digest: Option<Sha256Hex>,
    pub claim_epoch: Option<i64>,
    pub created_at: Rfc3339Timestamp,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemEvidence {
    pub item_id: i64,
    pub criterion: String,
    pub reviewer: Option<RoomKey>,
    pub verdict: Option<AcceptanceVerdict>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgressEvidence {
    pub progress_id: i64,
    pub attempt_id: i64,
    pub body: String,
    pub body_digest: Sha256Hex,
    pub created_at: Rfc3339Timestamp,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuestEventEntry {
    pub event_id: i64,
    pub previous_state: Option<QuestState>,
    pub state: QuestState,
    pub claim_epoch: i64,
    pub occurred_at: Rfc3339Timestamp,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReportOutcome {
    Progress {
        progress_id: i64,
    },
    Submitted {},
    /// `state` stays `submitted` until the last verdict closes the review.
    Reviewed {
        state: QuestState,
        successor_id: Option<i64>,
    },
}
