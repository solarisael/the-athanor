//! Snapshot and subscription are one critical section per topic. Publishers
//! use that same lock through broadcast, so every delta follows the cut.

use crate::Result;
use hearth_ids::{Sha256Hex, Slug};
use protocol::{
    EventMeta, Failure, FailureClass, PROTOCOL_VERSION, ServerBody, ServerEnvelope, ServerEvent,
    ServerResponse, SubscriptionTopic as Topic,
};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    sync::{Mutex, MutexGuard},
};
use tokio::sync::broadcast;

const WINDOW: usize = 32;

pub(super) struct Hub {
    recall: Mutex<Projection>,
    receipts: Mutex<Projection>,
    chat: Mutex<Projection>,
}

struct Projection {
    id: Slug,
    sequence: u64,
    snapshot: VecDeque<ServerEvent>,
    limit: usize,
    deltas: broadcast::Sender<ServerEnvelope>,
}

impl Hub {
    pub fn new() -> Result<Self> {
        Ok(Self {
            recall: Projection::new("recall", 1)?,
            receipts: Projection::new("receipts", WINDOW)?,
            chat: Projection::new("chat", WINDOW)?,
        })
    }

    pub fn subscribe(
        &self,
        topic: Topic,
    ) -> Result<(ServerResponse, broadcast::Receiver<ServerEnvelope>)> {
        let projection = self.lock(topic)?;
        let response = ServerResponse::Subscribed {
            topic,
            sequence: projection.sequence,
            snapshot: projection.snapshot.iter().cloned().collect(),
        };

        Ok((response, projection.deltas.subscribe()))
    }

    pub fn publish(&self, event: ServerEvent) -> Result<()> {
        let topic = match &event {
            ServerEvent::RecallDelta { hits } => {
                if hits.iter().any(|hit| !hit.score.is_finite()) {
                    return Err(Failure::new(
                        FailureClass::InvalidInput,
                        "recall_score",
                        "sessions",
                        "Non-finite recall score",
                    ));
                }
                Topic::Recall
            }
            ServerEvent::ChatDelta { .. } => Topic::Chat,
            ServerEvent::ReceiptDelta { .. }
            | ServerEvent::SpiritChanged { .. }
            | ServerEvent::KnockDelivered { .. } => Topic::Receipts,
        };

        self.lock(topic)?.publish(event)
    }

    fn lock(&self, topic: Topic) -> Result<MutexGuard<'_, Projection>> {
        let slot = match topic {
            Topic::Recall => &self.recall,
            Topic::Receipts => &self.receipts,
            Topic::Chat => &self.chat,
        };

        slot.lock().map_err(|_| projection_error())
    }
}

impl Projection {
    fn new(id: &str, limit: usize) -> Result<Mutex<Self>> {
        Ok(Mutex::new(Self {
            id: Slug::parse(id).map_err(|_| projection_error())?,
            sequence: 0,
            snapshot: VecDeque::new(),
            limit,
            deltas: broadcast::Sender::new(WINDOW),
        }))
    }

    fn publish(&mut self, event: ServerEvent) -> Result<()> {
        let sequence = self.sequence.checked_add(1).ok_or_else(projection_error)?;

        if self.snapshot.len() == self.limit {
            self.snapshot.pop_front();
        }

        self.snapshot.push_back(event);
        self.sequence = sequence;

        if self.deltas.receiver_count() == 0 {
            return Ok(());
        }

        let mut digest = Sha256::new();
        serde_json::to_writer(&mut digest, &self.snapshot).map_err(|_| projection_error())?;
        let meta = EventMeta {
            projection_id: self.id.clone(),
            sequence,
            state_hash: Sha256Hex::parse(format!("{:x}", digest.finalize()))
                .map_err(|_| projection_error())?,
        };
        let event = self.snapshot.back().ok_or_else(projection_error)?.clone();

        // The last receiver may have disconnected. The snapshot still advanced.
        let _ = self.deltas.send(ServerEnvelope {
            version: PROTOCOL_VERSION,
            request_id: None,
            correlation_id: None,
            body: ServerBody::Event { meta, event },
        });
        Ok(())
    }
}

fn projection_error() -> Failure {
    Failure::new(
        FailureClass::Internal,
        "projection_unavailable",
        "sessions",
        "Room projection unavailable",
    )
}
