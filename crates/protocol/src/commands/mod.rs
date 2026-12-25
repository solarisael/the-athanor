//! Internally-tagged wire command union: impossible cross-command field contamination,
//! zero `RawClientCommand` 32-Option bags, zero `serde_json::Value` payloads.

pub mod hallway;
pub mod memory;
pub mod planes;
pub mod runtime;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClientCommand {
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
}
