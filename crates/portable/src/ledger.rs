use hearth_ids::{RoomKey, UuidLower};
use protocol::{
    Failure, FailureClass, PortableControl, PortableReply as Reply, PortableRequest as Request,
    commands::runtime::ChatSay,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    mem,
    time::{Duration, SystemTime},
};

const LEASE_SECS: u32 = 30;
const LEASE: Duration = Duration::from_secs(LEASE_SECS as u64);
const MAX_INSTANCES: usize = 256;
const MAX_PENDING: usize = 256;
// enough: last 4096 retired IDs and turns per room; archive if retries need a longer window.
const HISTORY: usize = 4096;

pub(super) enum Change<T> {
    Read(T),
    Commit(T),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Ledger {
    room: RoomKey,
    instances: BTreeMap<UuidLower, Instance>,
    chat_recipient: Option<UuidLower>,
    retired: VecDeque<UuidLower>,
    turns: VecDeque<UuidLower>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Instance {
    expires: SystemTime,
    messages: Vec<ChatSay>,
    controls: Vec<PortableControl>,
}

impl Ledger {
    pub fn new(room: RoomKey) -> Self {
        Self {
            room,
            instances: BTreeMap::new(),
            chat_recipient: None,
            retired: VecDeque::new(),
            turns: VecDeque::new(),
        }
    }

    pub fn valid_for(&self, room: &RoomKey) -> bool {
        if self.room != *room
            || self.instances.len() > MAX_INSTANCES
            || self.retired.len() > HISTORY
            || self.turns.len() > HISTORY
        {
            return false;
        }

        self.valid_inboxes()
    }

    fn valid_inboxes(&self) -> bool {
        if let Some(id) = self.chat_recipient
            && !self.instances.contains_key(&id)
        {
            return false;
        }

        for (id, instance) in &self.instances {
            if instance.controls.len() + instance.messages.len() > MAX_PENDING
                || self.retired.contains(id)
            {
                return false;
            }
            if !instance.messages.is_empty() && self.chat_recipient != Some(*id) {
                return false;
            }
        }

        true
    }

    // Never let a backwards clock step turn a 30-second lease into an indefinite claim.
    pub fn expire(&mut self, now: SystemTime) -> bool {
        let before = self.instances.len();
        let expired = self.instances.extract_if(.., |_, instance| {
            instance.expires <= now || instance.expires > now + LEASE
        });

        for (id, _) in expired {
            remember(&mut self.retired, id);
        }

        if let Some(id) = self.chat_recipient
            && !self.instances.contains_key(&id)
        {
            self.chat_recipient = None;
        }

        self.instances.len() != before
    }

    pub fn apply(&mut self, request: Request) -> Result<Change<Reply>, Failure> {
        let reply = match request {
            Request::Status {} => {
                return Ok(Change::Read(Reply::Status {
                    instances: self.instances.keys().copied().collect(),
                    chat_recipient: self.chat_recipient,
                }));
            }
            Request::Attach {
                instance_id,
                chat_recipient,
            } => {
                self.attach(instance_id, chat_recipient)?;
                Reply::Attached {
                    instance_id,
                    lease_secs: LEASE_SECS,
                }
            }
            Request::Heartbeat { instance_id } => {
                self.live(instance_id)?.expires = SystemTime::now() + LEASE;
                Reply::Heartbeat {
                    instance_id,
                    lease_secs: LEASE_SECS,
                }
            }
            Request::Detach { instance_id } => {
                self.instances.remove(&instance_id).ok_or_else(not_live)?;
                remember(&mut self.retired, instance_id);

                if self.chat_recipient == Some(instance_id) {
                    self.chat_recipient = None;
                }

                Reply::Detached { instance_id }
            }
            Request::Control {
                instance_id,
                control,
            } => {
                self.inbox(instance_id)?.controls.push(control);
                Reply::ControlQueued { instance_id }
            }
            Request::ChatDelivery { instance_id } => {
                let instance = self.live(instance_id)?;
                let empty = instance.controls.is_empty() && instance.messages.is_empty();
                let delivery = Reply::ChatDelivery {
                    messages: mem::take(&mut instance.messages),
                    controls: mem::take(&mut instance.controls),
                };

                if empty {
                    return Ok(Change::Read(delivery));
                }

                delivery
            }
        };

        Ok(Change::Commit(reply))
    }

    fn attach(&mut self, id: UuidLower, recipient: bool) -> Result<(), Failure> {
        if self.instances.contains_key(&id) || self.retired.contains(&id) {
            return Err(Failure::new(
                FailureClass::Conflict,
                "instance_reused",
                "portable",
                "Attach requires a fresh instance ID",
            ));
        }
        if self.instances.len() >= MAX_INSTANCES {
            return Err(full());
        }
        if recipient && self.chat_recipient.is_some() {
            return Err(Failure::new(
                FailureClass::Conflict,
                "chat_owner_taken",
                "portable",
                "Another live session owns room chat",
            ));
        }

        if recipient {
            self.chat_recipient = Some(id);
        }

        self.instances.insert(
            id,
            Instance {
                expires: SystemTime::now() + LEASE,
                messages: Vec::new(),
                controls: Vec::new(),
            },
        );

        Ok(())
    }

    pub fn deliver(&mut self, message: ChatSay) -> Result<Change<()>, Failure> {
        let recipient = self.chat_recipient.ok_or_else(|| {
            Failure::new(
                FailureClass::PreconditionFailed,
                "no_chat_recipient",
                "portable",
                "No live session owns room chat",
            )
        })?;
        let turn_id = message.turn_id;

        if self.turns.contains(&turn_id) {
            return Err(Failure::new(
                FailureClass::Conflict,
                "duplicate_turn",
                "portable",
                "Chat turn already queued or delivered",
            ));
        }

        self.inbox(recipient)?.messages.push(message);
        remember(&mut self.turns, turn_id);

        Ok(Change::Commit(()))
    }

    fn live(&mut self, id: UuidLower) -> Result<&mut Instance, Failure> {
        self.instances.get_mut(&id).ok_or_else(not_live)
    }

    fn inbox(&mut self, id: UuidLower) -> Result<&mut Instance, Failure> {
        let instance = self.live(id)?;

        if instance.controls.len() + instance.messages.len() >= MAX_PENDING {
            return Err(full());
        }

        Ok(instance)
    }
}

fn remember(history: &mut VecDeque<UuidLower>, id: UuidLower) {
    if history.len() == HISTORY {
        history.pop_front();
    }

    history.push_back(id);
}

fn not_live() -> Failure {
    Failure::new(
        FailureClass::NotFound,
        "instance_not_live",
        "portable",
        "No active lease for this instance",
    )
}

pub(super) fn full() -> Failure {
    Failure::new(
        FailureClass::RateLimited,
        "session_capacity",
        "portable",
        "Session registry or inbox at capacity",
    )
}
