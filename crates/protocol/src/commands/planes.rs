//! Docket, Restart, and GIGA plane commands — tagged action enums (zero 17-Option bags).

use hearth::machines::{
    docket::AcceptanceVerdict,
    giga::GigaReviewEvent,
    restart::RestartEvent,
};
use hearth_ids::{NonEmptyText, PositiveId, Sha256Hex, Slug, UuidLower};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum DocketAction {
    PostQuest {
        goal_id: PositiveId,
        slug: Slug,
        title: NonEmptyText<240>,
    },
    Claim {
        quest_id: PositiveId,
    },
    Submit {
        quest_id: PositiveId,
        attempt_id: PositiveId,
        summary: NonEmptyText<8_192>,
    },
    SettleItem {
        quest_id: PositiveId,
        item_id: PositiveId,
        verdict: AcceptanceVerdict,
    },
    Abandon {
        quest_id: PositiveId,
        reason: NonEmptyText<512>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum RestartAction {
    Request {
        reason: NonEmptyText<512>,
        capability_digest: Sha256Hex,
    },
    Transition {
        intent_id: UuidLower,
        event: RestartEvent,
        proof_digest: Sha256Hex,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GigaReviewCommand {
    pub candidate_id: PositiveId,
    pub event: GigaReviewEvent,
    #[serde(default)]
    pub note: Option<NonEmptyText<2_048>>,
}
