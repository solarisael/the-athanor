//! One room's portable inbox, live chat deliveries and topic projections.

mod chat;
mod hub;
mod knock;

pub use chat::SayTurn;
pub use knock::{KnockObservation, KnockTurn};

use hearth::machines::Transition;
use hearth_ids::RoomKey;
use hub::Hub;
use portable::Registry;
use protocol::{
    Failure, PortableReply, PortableRequest, ServerEnvelope, ServerEvent, ServerResponse,
    SubscriptionTopic, commands::runtime::ChatSay,
};
use std::{path::Path, sync::Arc, time::Duration};
use tokio::sync::broadcast;

type Result<T> = std::result::Result<T, Failure>;

#[derive(Clone)]
pub struct Sessions {
    room: Arc<LiveRoom>,
    delivery_timeout: Duration,
}

struct LiveRoom {
    registry: Registry,
    hub: Hub,
}

impl Sessions {
    pub fn open(root: &Path, room: &RoomKey) -> Result<Self> {
        let registry = Registry::open(root, room)?;

        Ok(Self {
            room: Arc::new(LiveRoom {
                registry,
                hub: Hub::new()?,
            }),
            delivery_timeout: Duration::from_secs(30),
        })
    }

    pub fn with_delivery_timeout(mut self, timeout: Duration) -> Self {
        self.delivery_timeout = timeout;
        self
    }

    pub async fn portable(&self, request: PortableRequest) -> Result<PortableReply> {
        self.room.registry.apply(request).await
    }

    /// Settlement acknowledges the durable operator line, not a spirit reply.
    /// Record the returned edges even when delivery failed.
    pub async fn say(&self, cmd: &ChatSay) -> (Result<ServerResponse>, Vec<Transition>) {
        let mut turn = SayTurn::new(cmd.turn_id);
        let outcome = turn
            .dispatch(&self.room.registry, cmd, self.delivery_timeout)
            .await;
        let phase = turn.phase();
        let turn_id = cmd.turn_id;
        // Refused/replayed text must never displace an accepted line.
        if let Err(failure) = outcome {
            return (Err(failure), turn.into_transitions());
        }

        let published = self.publish(ServerEvent::ChatDelta {
            turn_id,
            phase,
            text: cmd.text.as_str().to_owned(),
        });

        let response = published.map(|()| ServerResponse::ChatSay { turn_id, phase });
        (response, turn.into_transitions())
    }

    /// Send the returned snapshot before polling the receiver. On lag, subscribe
    /// again rather than applying a delta across a sequence gap.
    pub fn subscribe(
        &self,
        topic: SubscriptionTopic,
    ) -> Result<(ServerResponse, broadcast::Receiver<ServerEnvelope>)> {
        self.room.hub.subscribe(topic)
    }

    pub fn publish(&self, event: ServerEvent) -> Result<()> {
        self.room.hub.publish(event)
    }
}
