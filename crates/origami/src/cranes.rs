use crate::{
    Room,
    boats::{Boat, EVENT_KIND, PAPER_BOAT_MAX_BODY_BYTES},
    sea::payload_digest,
};
use CraneError::Poison;
use anyhow::{Result, bail};
use async_nats::jetstream::AckKind;
use async_nats::jetstream::{
    self,
    consumer::{self, PullConsumer},
    stream,
};
use futures_util::StreamExt;
use hearth::machines::Transition;
use hearth::machines::{
    StateAtom,
    keeper_and_crane::{CraneOutboxEvent as Event, CraneOutboxState as State, step_crane},
};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::time::Duration;

pub const MAX_ATTEMPTS: i32 = 5;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum PoisonReason {
    Oversize,
    Malformed,
    Version,
    Room,
    Lane,
    Subject,
    Pawprint,
    UnavailableBoat,
    CorruptBoat,
}

#[derive(Debug)]
pub enum CraneError {
    Poison(PoisonReason),
    Transient(anyhow::Error),
}

impl From<sqlx::Error> for CraneError {
    fn from(error: sqlx::Error) -> Self {
        Self::Transient(error.into())
    }
}
impl std::fmt::Display for CraneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for CraneError {}

#[derive(Debug)]
pub enum ReceiveOutcome {
    Accepted(Boat),
    Duplicate,
    DeadLettered(PoisonReason),
    Idle,
}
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

    pub async fn settle(self, room: &Room<'_>, event: Event) -> Result<Transition> {
        if self.pointer.room != room.key.as_str() {
            bail!("foreign lease");
        }
        let id = self.pointer.outbox_id;
        let event = if event == Event::Retry && self.attempt >= MAX_ATTEMPTS {
            Event::Exhaust
        } else {
            event
        };
        let (next, transition) = step_crane(id.to_string(), State::Leased, event)?;
        let delay = if event == Event::Retry {
            self.attempt
        } else {
            0
        };

        sqlx::query("UPDATE crane_outbox SET state=$1,available_at=clock_timestamp()+$5::int*interval '1 second'
            WHERE outbox_id=$2 AND room=$3 AND attempts=$4 AND state='leased'
            AND updated_at>clock_timestamp()-interval '30 seconds' RETURNING outbox_id")
            .bind(next.as_str()).bind(id).bind(room.key.as_str()).bind(self.attempt).bind(delay).fetch_one(room.pool).await?;
        Ok(transition)
    }
}

pub enum LeaseOutcome {
    Ready(Lease),
    Deferred,
    Exhausted,
    Idle,
}

impl Room<'_> {
    pub async fn lease(&self, changes: &mut Vec<Transition>) -> Result<LeaseOutcome> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query_as::<_, (i64, i32, String)>(
            "SELECT outbox_id,attempts,state FROM crane_outbox
            WHERE room=$1 AND lane=$2 AND ((state='pending' AND available_at<=clock_timestamp())
            OR (state='leased' AND updated_at<=clock_timestamp()-interval '30 seconds'))
            ORDER BY outbox_id LIMIT 1 FOR UPDATE SKIP LOCKED",
        )
        .bind(self.key.as_str())
        .bind(EVENT_KIND)
        .fetch_optional(&mut *tx)
        .await?;

        let Some((id, attempt, state)) = row else {
            return Ok(LeaseOutcome::Idle);
        };
        let exhausted = attempt >= MAX_ATTEMPTS;
        let mut edges = Vec::new();
        // Hearth permits exhaustion only from leased. Reserve a capped pending row
        // without counting a publish attempt or handing its pointer to a publisher.
        if state == State::Pending.as_str() {
            let (next, edge) = step_crane(id.to_string(), State::Pending, Event::Lease)?;
            let count = if exhausted { attempt } else { attempt + 1 };
            let pointer = sqlx::query_as(
                "UPDATE crane_outbox SET state=$1,attempts=$2 WHERE outbox_id=$3
                RETURNING room,lane,outbox_id,record_id,digest",
            )
            .bind(next.as_str())
            .bind(count)
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;

            if !exhausted {
                tx.commit().await?;
                changes.push(edge);
                return Ok(LeaseOutcome::Ready(Lease {
                    pointer,
                    attempt: count,
                }));
            }
            edges.push(edge);
        }

        let (event, outcome) = if exhausted {
            (Event::Exhaust, LeaseOutcome::Exhausted)
        } else {
            (Event::Retry, LeaseOutcome::Deferred)
        };
        let (next, edge) = step_crane(id.to_string(), State::Leased, event)?;
        sqlx::query("UPDATE crane_outbox SET state=$1,available_at=clock_timestamp()+interval '1 second' WHERE outbox_id=$2")
            .bind(next.as_str()).bind(id).execute(&mut *tx).await?;
        tx.commit().await?;
        changes.append(&mut edges);
        changes.push(edge);
        Ok(outcome)
    }

    pub async fn accept(
        &self,
        payload: &[u8],
        key: &[u8; 32],
    ) -> Result<ReceiveOutcome, CraneError> {
        if payload.len() > MAX_BYTES {
            return Err(Poison(PoisonReason::Oversize));
        }
        let crane: Crane =
            serde_json::from_slice(payload).map_err(|_| Poison(PoisonReason::Malformed))?;
        let p = crane.pointer;

        if crane.version != 1 {
            return Err(Poison(PoisonReason::Version));
        }
        if p.room != self.key.as_str() {
            return Err(Poison(PoisonReason::Room));
        }
        if p.lane != EVENT_KIND {
            return Err(Poison(PoisonReason::Lane));
        }
        p.signature(key)
            .map_err(CraneError::Transient)?
            .verify_slice(&crane.pawprint)
            .map_err(|_| Poison(PoisonReason::Pawprint))?;

        let mut tx = self.pool.begin().await?;
        let boat=sqlx::query_as::<_,Boat>("SELECT * FROM active_boats WHERE room=$1 AND id=$2 AND outbox_id=$3 AND digest=$4
            AND octet_length(body)<=$5 AND created_at BETWEEN clock_timestamp()-interval '7 days' AND clock_timestamp() FOR SHARE")
            .bind(&p.room).bind(p.record_id).bind(p.outbox_id).bind(&p.digest).bind(PAPER_BOAT_MAX_BODY_BYTES as i32)
            .fetch_optional(&mut *tx).await?.ok_or(Poison(PoisonReason::UnavailableBoat))?;
        boat.verify()
            .map_err(|_| Poison(PoisonReason::CorruptBoat))?;

        let applied=sqlx::query("INSERT INTO boat_inbox(room,memory_id) VALUES($1,$2)
            ON CONFLICT(room) DO UPDATE SET memory_id=excluded.memory_id WHERE boat_inbox.memory_id<excluded.memory_id")
            .bind(p.room).bind(p.record_id).execute(&mut *tx).await?.rows_affected();
        tx.commit().await?;

        if applied == 1 {
            Ok(ReceiveOutcome::Accepted(boat))
        } else {
            Ok(ReceiveOutcome::Duplicate)
        }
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
        if config.filter_subject != subject {
            bail!("consumer route mismatch");
        }
        if config.ack_policy != consumer::AckPolicy::Explicit {
            bail!("consumer ack mismatch");
        }
        Ok(Self {
            room,
            key,
            js,
            consumer,
            subject,
        })
    }

    pub async fn relay(&self, changes: &mut Vec<Transition>) -> Result<Option<u64>> {
        let lease = loop {
            match self.room.lease(changes).await? {
                LeaseOutcome::Ready(lease) => break lease,
                LeaseOutcome::Idle => return Ok(None),
                LeaseOutcome::Deferred | LeaseOutcome::Exhausted => continue,
            }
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
            Err(_) => Event::Retry,
        };
        changes.push(lease.settle(&self.room, event).await?);
        sent.map(Some)
    }

    pub async fn receive(&self) -> Result<ReceiveOutcome, CraneError> {
        let mut batch = self
            .consumer
            .batch()
            .max_messages(1)
            .expires(Duration::from_secs(1))
            .messages()
            .await
            .map_err(|e| CraneError::Transient(e.into()))?;
        let Some(message) = batch.next().await else {
            return Ok(ReceiveOutcome::Idle);
        };
        let msg = message.map_err(|e| CraneError::Transient(anyhow::Error::from_boxed(e)))?;
        let result = self.process(&msg).await;
        let ack = match &result {
            Ok(ReceiveOutcome::DeadLettered(_)) => msg.ack_with(AckKind::Term).await,
            Ok(_) => msg.double_ack().await,
            Err(_) => {
                msg.ack_with(AckKind::Nak(Some(Duration::from_secs(1))))
                    .await
            }
        };
        ack.map_err(|e| CraneError::Transient(anyhow::Error::from_boxed(e)))?;
        result
    }

    async fn process(&self, msg: &jetstream::Message) -> Result<ReceiveOutcome, CraneError> {
        let result = if msg.subject.as_str() != self.subject {
            Err(Poison(PoisonReason::Subject))
        } else {
            self.room.accept(&msg.payload, self.key).await
        };
        let Err(Poison(reason)) = result else {
            return result;
        };
        let info = msg
            .info()
            .map_err(|e| CraneError::Transient(anyhow::Error::from_boxed(e)))?;
        sqlx::query(
            "INSERT INTO crane_dead_letters(room,stream_sequence,payload_digest,reason)
            VALUES ($1,$2,$3,$4) ON CONFLICT(room,stream_sequence) DO NOTHING",
        )
        .bind(self.room.key.as_str())
        .bind(info.stream_sequence as i64)
        .bind(payload_digest(&msg.payload))
        .bind(format!("{reason:?}"))
        .execute(self.room.pool)
        .await?;
        Ok(ReceiveOutcome::DeadLettered(reason))
    }
}
