use crate::{
    Room,
    boats::{Boat, EVENT_KIND, source_identity},
    sea::payload_digest,
};
use anyhow::{Context, Result, ensure};
use async_nats::jetstream::{
    self,
    consumer::{self, PullConsumer},
    stream,
};
use futures_util::StreamExt;
use hearth::machines::{
    StateAtom,
    keeper_and_crane::{CraneOutboxEvent as Event, CraneOutboxState as State, step_crane},
};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::time::Duration;

const MAX_ATTEMPTS: i32 = 5;
const MAX_BYTES: usize = 1024;

#[derive(Serialize, Deserialize, sqlx::FromRow)]
#[serde(deny_unknown_fields)]
struct Pointer {
    room: String,
    lane: String,
    outbox_id: i64,
    record_id: i64,
    digest: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Crane {
    version: u8,
    pointer: Pointer,
    pawprint: [u8; 32],
}

impl Pointer {
    fn signature(&self, key: &[u8; 32]) -> Result<Hmac<Sha256>> {
        let mut mac = Hmac::<Sha256>::new_from_slice(key)?;
        mac.update(b"origami.v1\0");
        mac.update(&serde_json::to_vec(self)?);
        Ok(mac)
    }
}

pub struct Lease {
    pointer: Pointer,
    attempt: i32,
}

impl Lease {
    pub fn encode(&self, key: &[u8; 32]) -> Result<Vec<u8>> {
        #[derive(Serialize)]
        struct Signed<'a> {
            version: u8,
            pointer: &'a Pointer,
            pawprint: [u8; 32],
        }
        let pawprint = self.pointer.signature(key)?.finalize().into_bytes().into();
        Ok(serde_json::to_vec(&Signed {
            version: 1,
            pointer: &self.pointer,
            pawprint,
        })?)
    }

    pub async fn settle(self, room: &Room<'_>, event: Event) -> Result<State> {
        ensure!(self.pointer.room == room.key.as_str(), "foreign lease");
        let id = self.pointer.outbox_id;
        let next = step_crane(id.to_string(), State::Leased, event)?.0;
        sqlx::query("UPDATE crane_outbox SET state=$1 WHERE outbox_id=$2 AND room=$3 AND attempts=$4 AND state='leased' RETURNING outbox_id")
            .bind(next.as_str()).bind(id).bind(room.key.as_str()).bind(self.attempt).fetch_one(room.pool).await?;
        Ok(next)
    }
}

impl Room<'_> {
    pub async fn lease(&self) -> Result<Option<Lease>> {
        let mut tx = self.pool.begin().await?;
        let row:Option<(i64,i32,String)>=sqlx::query_as("SELECT outbox_id,attempts,state FROM crane_outbox
            WHERE room=$1 AND lane=$2 AND (state='pending' OR (state='leased' AND updated_at < clock_timestamp()-interval '30 seconds'))
            ORDER BY outbox_id LIMIT 1 FOR UPDATE SKIP LOCKED")
            .bind(self.key.as_str()).bind(EVENT_KIND).fetch_optional(&mut *tx).await?;

        let Some((id, attempts, state)) = row else {
            return Ok(None);
        };
        if state == State::Leased.as_str() {
            let event = if attempts >= MAX_ATTEMPTS {
                Event::Exhaust
            } else {
                Event::Retry
            };
            let next = step_crane(id.to_string(), State::Leased, event)?.0;
            sqlx::query("UPDATE crane_outbox SET state=$1 WHERE outbox_id=$2")
                .bind(next.as_str())
                .bind(id)
                .execute(&mut *tx)
                .await?;

            if next == State::DeadLetter {
                tx.commit().await?;
                anyhow::bail!("crane {id} exhausted after lease expiry");
            }
        }

        let next = step_crane(id.to_string(), State::Pending, Event::Lease)?.0;
        let pointer=sqlx::query_as("UPDATE crane_outbox SET state=$1,attempts=attempts+1 WHERE outbox_id=$2 RETURNING room,lane,outbox_id,record_id,digest")
            .bind(next.as_str()).bind(id).fetch_one(&mut *tx).await?;
        tx.commit().await?;
        Ok(Some(Lease {
            pointer,
            attempt: attempts + 1,
        }))
    }

    /// A replay or delayed pointer never returns the body a second time.
    pub async fn accept(&self, payload: &[u8], key: &[u8; 32]) -> Result<Option<Boat>> {
        ensure!(payload.len() <= MAX_BYTES, "oversize crane");
        let crane: Crane = serde_json::from_slice(payload)?;
        let p = crane.pointer;
        ensure!(crane.version == 1, "unknown crease");
        ensure!(p.room == self.key.as_str(), "foreign crane");
        ensure!(p.lane == EVENT_KIND, "wrong lane");
        p.signature(key)?.verify_slice(&crane.pawprint)?;

        let mut tx = self.pool.begin().await?;
        let boat:Boat=sqlx::query_as("SELECT * FROM active_boats WHERE room=$1 AND id=$2 AND outbox_id=$3 AND digest=$4
            AND created_at BETWEEN clock_timestamp()-interval '7 days' AND clock_timestamp() FOR SHARE")
            .bind(&p.room).bind(p.record_id).bind(p.outbox_id).bind(&p.digest).fetch_one(&mut *tx).await?;
        ensure!(
            payload_digest(boat.body.as_bytes()) == p.digest,
            "boat digest mismatch"
        );
        ensure!(
            source_identity(&p.room, boat.operator_key.as_deref(), &boat.body) == boat.source_path,
            "boat source mismatch"
        );

        let applied=sqlx::query("INSERT INTO boat_inbox(room,memory_id) VALUES($1,$2)
            ON CONFLICT(room) DO UPDATE SET memory_id=excluded.memory_id WHERE boat_inbox.memory_id<excluded.memory_id")
            .bind(p.room).bind(p.record_id).execute(&mut *tx).await?.rows_affected();
        tx.commit().await?;
        Ok((applied == 1).then_some(boat))
    }
}

/// One durable pull consumer per authenticated room and connection, reused across pulls.
pub struct Broker<'a> {
    room: Room<'a>,
    key: &'a [u8; 32],
    js: jetstream::Context,
    consumer: PullConsumer,
    subject: String,
}

impl<'a> Broker<'a> {
    pub async fn open(
        client: async_nats::Client,
        room: Room<'a>,
        key: &'a [u8; 32],
    ) -> Result<Self> {
        let js = jetstream::new(client);
        let subject = format!("athanor.boat.ready.{}", room.key.as_str());
        let stream = js
            .get_or_create_stream(stream::Config {
                name: "ATHANOR_BOAT_READY_V1".into(),
                subjects: vec!["athanor.boat.ready.*".into()],
                max_messages: 100000,
                max_age: Duration::from_secs(604800),
                max_message_size: MAX_BYTES as i32,
                ..Default::default()
            })
            .await?;
        let name = format!("boat-{}", room.key.as_str());
        let consumer = stream
            .get_or_create_consumer(
                &name,
                consumer::pull::Config {
                    durable_name: Some(name.clone()),
                    filter_subject: subject.clone(),
                    ack_policy: consumer::AckPolicy::Explicit,
                    max_deliver: MAX_ATTEMPTS.into(),
                    ack_wait: Duration::from_secs(30),
                    ..Default::default()
                },
            )
            .await?;
        let config = &consumer.cached_info().config;
        ensure!(config.filter_subject == subject, "consumer route mismatch");
        ensure!(
            config.ack_policy == consumer::AckPolicy::Explicit,
            "consumer ack mismatch"
        );
        Ok(Self {
            room,
            key,
            js,
            consumer,
            subject,
        })
    }

    pub async fn relay(&self) -> Result<Option<u64>> {
        let Some(lease) = self.room.lease().await? else {
            return Ok(None);
        };
        let payload = lease.encode(self.key)?;
        let mut headers = async_nats::HeaderMap::new();
        headers.insert("Nats-Msg-Id", payload_digest(&payload));
        let sent = async {
            let ack = self
                .js
                .publish_with_headers(self.subject.clone(), headers, payload.into())
                .await?
                .await?;
            Ok::<_, anyhow::Error>(ack.sequence)
        }
        .await;
        let event = match &sent {
            Ok(_) => Event::Publish,
            Err(_) if lease.attempt >= MAX_ATTEMPTS => Event::Exhaust,
            Err(_) => Event::Retry,
        };
        lease.settle(&self.room, event).await?;
        sent.map(Some)
    }

    pub async fn receive(&self) -> Result<Option<Boat>> {
        let mut batch = self
            .consumer
            .batch()
            .max_messages(1)
            .expires(Duration::from_secs(5))
            .messages()
            .await?;
        let msg = batch
            .next()
            .await
            .context("no crane available")?
            .map_err(anyhow::Error::from_boxed)?;
        ensure!(msg.subject.as_str() == self.subject, "wrong subject");
        let result = self.room.accept(&msg.payload, self.key).await?;
        msg.double_ack().await.map_err(anyhow::Error::from_boxed)?;
        Ok(result)
    }
}
