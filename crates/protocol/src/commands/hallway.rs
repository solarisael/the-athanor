//! Hallway messaging and Knock wire commands.

use hearth::machines::hallway_knock::KnockEvent;
use hearth_ids::{NonEmptyText, PositiveId, RoomKey, Slug, UuidLower};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HallwayPost {
    pub hallway: Slug,
    pub body: NonEmptyText<16_384>,
    #[serde(default)]
    pub thread: Option<Slug>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<PositiveId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HallwayKnockCreate {
    pub target_room: RoomKey,
    pub prompt: NonEmptyText<8_192>,
    pub ttl_secs: NonZeroU32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_sequence: Option<PositiveId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HallwayKnockStep {
    pub knock_id: UuidLower,
    pub event: KnockEvent,
}

/// Returned only to the holder of a linked Knock on claim.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnockLetter {
    pub sequence: i64,
    pub hallway: String,
    pub from_room: String,
    pub thread: Option<String>,
    pub body: String,
}
