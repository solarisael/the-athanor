//! Portable sessions address an exact instance in the authenticated room.

use crate::commands::runtime::ChatSay;
use hearth_ids::{NonEmptyText, UuidLower};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum PortableRequest {
    Attach {
        instance_id: UuidLower,
        chat_recipient: bool,
    },
    Heartbeat {
        instance_id: UuidLower,
    },
    Detach {
        instance_id: UuidLower,
    },
    Status {},
    ChatDelivery {
        instance_id: UuidLower,
    },
    Control {
        instance_id: UuidLower,
        control: PortableControl,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PortableControl {
    Deliver { text: NonEmptyText<32_768> },
    Interrupt {},
    Compact {},
    Close {},
    Restart {},
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum PortableReply {
    Attached {
        instance_id: UuidLower,
        lease_secs: u32,
    },
    Heartbeat {
        instance_id: UuidLower,
        lease_secs: u32,
    },
    Detached {
        instance_id: UuidLower,
    },
    Status {
        instances: Vec<UuidLower>,
        chat_recipient: Option<UuidLower>,
    },
    ChatDelivery {
        messages: Vec<ChatSay>,
        controls: Vec<PortableControl>,
    },
    ControlQueued {
        instance_id: UuidLower,
    },
}
