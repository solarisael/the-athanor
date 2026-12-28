//! Internally-tagged wire command union: impossible cross-command field contamination,
//! no optional-field bags or untyped payloads.

pub mod commons;
pub mod continuity;
pub mod hallway;
pub mod library;
pub mod magic;
pub mod memory;
pub mod planes;
pub mod quests;
pub mod research;
pub mod runtime;

use crate::SubscriptionTopic;
use hearth::machines::{docket::AcceptanceVerdict, spells::VerifierStatus};
use hearth_ids::{HarnessSession, NonEmptyText, PositiveId, Slug, Specialty, WorkStage};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU16;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClientCommand {
    Commons(commons::Command),
    Continuity(continuity::Command),
    Library(library::Command),
    Magic(magic::Command),
    Quests(quests::Command),
    Research(research::Command),
    RecallQuery(memory::RecallQuery),
    RememberWrite(memory::RememberWrite),
    AmendMemory(memory::AmendMemory),
    CanonWrite(memory::CanonWrite),
    HallwayPost(hallway::HallwayPost),
    HallwayKnockCreate(hallway::HallwayKnockCreate),
    HallwayKnockStep(hallway::HallwayKnockStep),
    Docket(planes::DocketAction),
    Restart(planes::RestartAction),
    GigaReview(planes::GigaReviewCommand),
    ChatSay(runtime::ChatSay),
    OrihonModeSet(runtime::OrihonModeSet),
    SpellCastRecord(runtime::SpellCastRecord),
    WorkerStep(runtime::WorkerStep),
    SpiritStep(runtime::SpiritStep),
    Subscribe {
        topic: SubscriptionTopic,
    },
    Unsubscribe {
        topic: SubscriptionTopic,
    },
    PrepareContext(PrepareContext),
    SpellCastEvidence {
        cast: runtime::SpellCastRecord,
        evidence: CastEvidence,
    },
    DocketSettleItem {
        quest_id: PositiveId,
        item_id: PositiveId,
        verdict: AcceptanceVerdict,
        attempt_id: PositiveId,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrepareContext {
    pub query: NonEmptyText<512>,
    pub max_bytes: NonZeroU16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub familiar: Option<NonEmptyText<128>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<Slug>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<NonEmptyText<128>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub specialty: Option<Specialty>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<WorkStage>,
    /// The session that starts with this prompt. It picks up what the room's other sessions said last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening: Option<HarnessSession>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CastEvidence {
    pub manifest_targets: u32,
    pub covered: u32,
    pub not_covered: u32,
    pub findings: u32,
    pub bad_quotes: u32,
    pub verifier: VerifierStatus,
}

impl ClientCommand {
    /// Receipt subscribers see the mutation family, not the supporting evidence.
    /// Chat and recall publish their own projections.
    pub fn receipt_operation(&self) -> Option<&'static str> {
        match self {
            Self::Commons(command) => command.receipt_operation(),
            Self::Continuity(command) => command.receipt_operation(),
            Self::Library(command) => command.receipt_operation(),
            Self::Magic(command) => command.receipt_operation(),
            Self::Quests(command) => command.receipt_operation(),
            Self::Research(command) => command.receipt_operation(),
            _ => self.core_receipt(),
        }
    }

    fn core_receipt(&self) -> Option<&'static str> {
        match self {
            Self::RecallQuery(_)
            | Self::PrepareContext(_)
            | Self::Subscribe { .. }
            | Self::Unsubscribe { .. }
            | Self::ChatSay(_) => None,
            Self::RememberWrite(_) => Some("remember_write"),
            Self::AmendMemory(_) => Some("amend_memory"),
            Self::CanonWrite(_) => Some("canon_write"),
            _ => self.plane_receipt(),
        }
    }

    fn plane_receipt(&self) -> Option<&'static str> {
        match self {
            Self::HallwayPost(_) => Some("hallway_post"),
            Self::HallwayKnockCreate(_) => Some("hallway_knock_create"),
            Self::HallwayKnockStep(_) => Some("hallway_knock_step"),
            Self::Docket(_) | Self::DocketSettleItem { .. } => Some("docket"),
            Self::Restart(_) => Some("restart"),
            Self::GigaReview(_) => Some("giga_review"),
            Self::OrihonModeSet(_) => Some("orihon_mode_set"),
            Self::SpellCastRecord(_) | Self::SpellCastEvidence { .. } => Some("spell_cast_record"),
            Self::WorkerStep(_) => Some("worker_step"),
            Self::SpiritStep(_) => Some("spirit_step"),
            _ => None,
        }
    }
}
