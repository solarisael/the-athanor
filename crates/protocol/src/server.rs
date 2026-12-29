//! Correlated command results and unsolicited projection updates.

use crate::{CommandMeta, EventMeta, Failure, PROTOCOL_VERSION, PortableReply};
use hearth::machines::{
    chat_say::SayPhase, giga::GigaReviewState, hallway_knock::HallwayKnockStatus,
    orihon::OrihonMode, restart::RestartState, spells::CastPhase, spirits::SpiritLifecycle,
    worker_lifecycle::InstancePhase,
};
use hearth_ids::{PositiveId, RoomKey, UuidLower};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerEnvelope {
    pub version: u16,
    pub request_id: Option<UuidLower>,
    pub correlation_id: Option<UuidLower>,
    pub body: ServerBody,
}

impl ServerEnvelope {
    pub fn response(meta: &CommandMeta, response: ServerResponse) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            request_id: Some(meta.request_id),
            correlation_id: meta.correlation_id,
            body: ServerBody::Response(response),
        }
    }

    /// A malformed request can fail before the host has a trusted header to echo.
    pub fn error(meta: Option<&CommandMeta>, failure: Failure) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            request_id: meta.map(|m| m.request_id),
            correlation_id: meta.and_then(|m| m.correlation_id),
            body: ServerBody::Error(failure),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ServerBody {
    Response(ServerResponse),
    Error(Failure),
    Event { meta: EventMeta, event: ServerEvent },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum HouseMode {
    Vault,
    Postgres,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum SubscriptionTopic {
    Recall,
    Receipts,
    Chat,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecallHit {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub amendments: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub neighbors: Vec<ThreadNeighbor>,
    pub id: String,
    pub title: String,
    pub excerpt: String,
    pub score: f64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThreadNeighbor {
    pub thread: String,
    pub direction: Direction,
    pub neighbor_id: PositiveId,
    pub title: String,
    pub excerpt: String,
    pub authority_state: hearth::machines::authority::RecordAuthority,
    pub superseded_by: Option<PositiveId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Previous,
    Next,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ServerResponse {
    Commons(crate::commands::commons::Reply),
    Continuity(crate::commands::continuity::Reply),
    Library(crate::commands::library::Reply),
    Magic(crate::commands::magic::Reply),
    Quests(crate::commands::quests::Reply),
    Research(crate::commands::research::Reply),
    Health {
        host_api: u16,
        schema_version: u16,
        mode: HouseMode,
        rooms: usize,
    },
    Spirits {
        rooms: Vec<RoomKey>,
    },
    Insula {
        transitions: u64,
    },
    Subscribed {
        topic: SubscriptionTopic,
        sequence: u64,
        snapshot: Vec<ServerEvent>,
    },
    Unsubscribed {
        topic: SubscriptionTopic,
    },
    ContextPrepared {
        text: String,
    },
    Portable {
        reply: PortableReply,
    },
    Recall {
        hits: Vec<RecallHit>,
    },
    RememberWrite {
        id: String,
    },
    AmendMemory {
        id: i64,
    },
    CanonWrite {
        id: i64,
    },
    HallwayPost {
        sequence: i64,
    },
    HallwayKnockCreate {
        knock_id: UuidLower,
    },
    HallwayKnockStep {
        knock_id: UuidLower,
        status: HallwayKnockStatus,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        letter: Option<crate::commands::hallway::KnockLetter>,
    },
    Docket {
        quest_id: i64,
        attempt_id: Option<i64>,
    },
    Restart {
        intent_id: UuidLower,
        state: RestartState,
    },
    GigaReview {
        candidate_id: PositiveId,
        state: GigaReviewState,
    },
    ChatSay {
        turn_id: UuidLower,
        phase: SayPhase,
    },
    OrihonModeSet {
        mode: OrihonMode,
    },
    SpellCastRecord {
        cast_id: UuidLower,
        phase: CastPhase,
    },
    WorkerStep {
        phase: InstancePhase,
    },
    SpiritStep {
        room: RoomKey,
        state: SpiritLifecycle,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ServerEvent {
    RecallDelta {
        hits: Vec<RecallHit>,
    },
    ReceiptDelta {
        request_id: UuidLower,
        operation: String,
    },
    ChatDelta {
        turn_id: UuidLower,
        phase: SayPhase,
        text: String,
    },
    SpiritChanged {
        room: RoomKey,
        state: SpiritLifecycle,
    },
    KnockDelivered {
        knock_id: UuidLower,
        from_room: RoomKey,
    },
}
