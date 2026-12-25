//! Strict edge envelopes: validated metadata and projection event headers.

use crate::commands::ClientCommand;
use hearth_ids::{OperatorKey, Rfc3339Timestamp, RoomKey, Sha256Hex, Slug, UuidLower};
use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u16 = 1;

const fn default_version() -> u16 { PROTOCOL_VERSION }
const fn default_max_hops() -> u8 { 4 }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandMeta {
    pub request_id: UuidLower,
    pub room: RoomKey,
    #[serde(default)]
    pub operator: Option<OperatorKey>,
    #[serde(default)]
    pub correlation_id: Option<UuidLower>,
    #[serde(default)]
    pub expires_at: Option<Rfc3339Timestamp>,
    #[serde(default = "default_max_hops")]
    pub max_hops: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventMeta {
    pub projection_id: Slug,
    pub sequence: u64,
    pub state_hash: Sha256Hex,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientEnvelope {
    #[serde(default = "default_version")]
    pub version: u16,
    pub meta: CommandMeta,
    pub command: ClientCommand,
}
