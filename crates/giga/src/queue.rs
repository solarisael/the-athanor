use hearth::machines::Transition;
use std::collections::HashSet;
use std::num::NonZeroU16;

use hearth::machines::{
    StateAtom,
    giga::{
        GigaQueueEvent as Event, GigaQueueState as State, is_purgable_by_maintenance, step_queue,
    },
};
use hearth_ids::{NonEmptyText, RoomKey, Sha256Hex};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, types::Json};

use crate::{
    Error, Store,
    review::{CandidateDraft, insert_candidates, validate_drafts},
};

const MAX_ATTEMPTS: i32 = 5;
const LEASE_SECONDS: i32 = 300;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceRole {
    User,
    Assistant,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub id: NonEmptyText<256>,
    pub role: SourceRole,
    pub sha256: Sha256Hex,
    /// Exact UTF-8 evidence; whitespace is part of the content digest.
    pub text: String,
}

/// Host-supplied harness identity; the adapter owns stability of session and key.
pub struct Capture {
    pub session: NonEmptyText<256>,
    pub key: NonEmptyText<256>,
    pub sources: Vec<Source>,
}

/// An opaque, room-bound attempt. Consumed on settlement; abandoned attempts expire in PostgreSQL.
pub struct Lease {
    room: RoomKey,
    event_id: i64,
    attempt: i32,
    nonce: String,
    sources: Vec<Source>,
}
impl Lease {
    pub fn event_id(&self) -> i64 {
        self.event_id
    }
    pub fn sources(&self) -> &[Source] {
        &self.sources
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct EventStatus {
    pub state: State,
    pub attempts: i32,
}

pub enum Settlement {
    Complete(Vec<CandidateDraft>),
    Retry,
    Exhaust,
}

impl Store {
    /// An exact retry returns the original id, even after retention removed the text.
    /// Changing the key cannot enqueue a previously captured turn again.
    pub async fn capture(&self, room: &RoomKey, capture: &Capture) -> Result<i64, Error> {
        validate_sources(&capture.sources)?;
        let mut tx = self.pool.begin().await?;

        let inserted = sqlx::query_scalar(
            "INSERT INTO giga_events (room, source_kind, payload, capture_session, capture_key)
             VALUES ($1, 'conversation_window', $2, $3, $4)
             ON CONFLICT (room, capture_session, capture_key) DO NOTHING RETURNING event_id",
        )
        .bind(room.as_str())
        .bind(Json(&capture.sources))
        .bind(capture.session.as_str())
        .bind(capture.key.as_str())
        .fetch_optional(&mut *tx)
        .await;

        match inserted {
            Ok(Some(id)) => {
                tx.commit().await?;
                return Ok(id);
            }
            Ok(None) => tx.rollback().await?,
            Err(sqlx::Error::Database(error))
                if error.table() == Some("giga_turn_identities") && error.is_unique_violation() =>
            {
                tx.rollback().await?
            }
            Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("GG001") => {
                return Err(Error::InvalidInput);
            }
            Err(error) => return Err(error.into()),
        }

        sqlx::query_scalar(
            "SELECT event_id FROM giga_turn_identities
             WHERE room = $1 AND capture_session = $2 AND capture_key = $3 AND ordinal = 1
               AND capture_digest = sha256(convert_to($4::jsonb::text, 'UTF8'))",
        )
        .bind(room.as_str())
        .bind(capture.session.as_str())
        .bind(capture.key.as_str())
        .bind(Json(&capture.sources))
        .fetch_optional(&self.pool)
        .await?
        .ok_or(Error::CaptureConflict)
    }

    /// Select one pending or expired event without waiting for another claimer.
    /// An expired final attempt is dead-lettered; a later call can claim the next row.
    pub async fn claim(&self, room: &RoomKey) -> Result<Claim, Error> {
        let mut tx = self.pool.begin().await?;
        let row: Option<(i64, String, i32)> = sqlx::query_as(
            "SELECT event_id, queue_state, attempts FROM giga_events
             WHERE room = $1 AND capture_key IS NOT NULL AND
                   (queue_state = $2 OR (queue_state = $3 AND lease_until <= clock_timestamp()))
             ORDER BY event_id LIMIT 1 FOR UPDATE SKIP LOCKED",
        )
        .bind(room.as_str())
        .bind(State::Pending.as_str())
        .bind(State::Leased.as_str())
        .fetch_optional(&mut *tx)
        .await?;

        let Some((event_id, state, attempt)) = row else {
            return Ok(Claim::default());
        };
        let state = State::parse(&state).ok_or(Error::InvalidState)?;
        let mut claim = Claim::default();

        if state == State::Leased {
            let event = if attempt >= MAX_ATTEMPTS {
                Event::Exhaust
            } else {
                Event::LeaseExpired
            };
            let (next, transition) = finish_event(&mut tx, event_id, event, None).await?;
            claim.transitions.push(transition);

            if next == State::DeadLetter {
                tx.commit().await?;
                return Ok(claim);
            }
        }

        claim
            .transitions
            .push(lease_event(&mut tx, event_id).await?);
        let record = sqlx::query_as(
            "SELECT attempts, lease_nonce::text, payload FROM giga_events WHERE event_id = $1",
        )
        .bind(event_id)
        .fetch_one(&mut *tx)
        .await;

        match record {
            Ok((attempt, nonce, Json(sources))) => {
                claim.lease = Some(Lease {
                    room: room.clone(),
                    event_id,
                    attempt,
                    nonce,
                    sources,
                })
            }
            Err(sqlx::Error::ColumnDecode { .. }) => {
                let (_, transition) = finish_event(&mut tx, event_id, Event::Exhaust, None).await?;
                claim.transitions.push(transition);
            }
            Err(error) => return Err(error.into()),
        }
        tx.commit().await?;

        Ok(claim)
    }

    /// Settle only the live lease. Candidate inserts commit with queue completion.
    pub async fn settle(
        &self,
        room: &RoomKey,
        lease: Lease,
        settlement: Settlement,
    ) -> Result<(State, Transition), Error> {
        if room != &lease.room {
            return Err(Error::StaleLease);
        }
        let mut tx = self.pool.begin().await?;
        lock_live_lease(&mut tx, &lease).await?;

        let event = match settlement {
            Settlement::Complete(drafts) => {
                validate_drafts(&drafts, lease.sources())?;
                insert_candidates(&mut tx, room, lease.event_id, drafts).await?;
                Event::Complete
            }
            Settlement::Retry if lease.attempt < MAX_ATTEMPTS => Event::Retry,
            Settlement::Retry | Settlement::Exhaust => Event::Exhaust,
        };

        // Candidate inserts can block after the initial lock and expiry check.
        let receipt = finish_event(&mut tx, lease.event_id, event, Some(&lease.nonce)).await?;
        tx.commit().await?;
        Ok(receipt)
    }

    pub async fn event_status(&self, room: &RoomKey, id: i64) -> Result<EventStatus, Error> {
        let (state, attempts): (String, i32) = sqlx::query_as(
            "SELECT queue_state, attempts FROM giga_events WHERE room = $1 AND event_id = $2",
        )
        .bind(room.as_str())
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(Error::NotFound)?;
        Ok(EventStatus {
            state: State::parse(&state).ok_or(Error::InvalidState)?,
            attempts,
        })
    }
}

fn validate_sources(sources: &[Source]) -> Result<(), Error> {
    if sources.is_empty() || sources.len() > 8 {
        return Err(Error::InvalidInput);
    }
    let mut seen = HashSet::new();
    if sources.iter().any(|source| {
        source.text.len() > 16384 || source.text.trim().is_empty() || source.text.contains('\0')
    }) {
        return Err(Error::InvalidInput);
    }
    if sources
        .iter()
        .any(|source| !seen.insert(source.id.as_str()))
    {
        return Err(Error::InvalidInput);
    }
    Ok(())
}

async fn lock_live_lease(db: &mut PgConnection, lease: &Lease) -> Result<(), Error> {
    let id: Option<i64> = sqlx::query_scalar(
        "SELECT event_id FROM giga_events WHERE event_id = $1 AND room = $2
         AND queue_state = $3 AND attempts = $4 AND lease_nonce = $5::text::uuid FOR UPDATE",
    )
    .bind(lease.event_id)
    .bind(lease.room.as_str())
    .bind(State::Leased.as_str())
    .bind(lease.attempt)
    .bind(&lease.nonce)
    .fetch_optional(&mut *db)
    .await?;
    let id = id.ok_or(Error::StaleLease)?;

    // Sample time after taking the row lock: a blocked stale holder cannot finish.
    let live: bool = sqlx::query_scalar(
        "SELECT COALESCE(lease_until > clock_timestamp(), false) FROM giga_events WHERE event_id = $1",
    ).bind(id).fetch_one(db).await?;
    if !live {
        return Err(Error::StaleLease);
    }
    Ok(())
}

async fn lease_event(db: &mut PgConnection, id: i64) -> Result<Transition, Error> {
    let (to, transition) = step_queue(id.to_string(), State::Pending, Event::Lease)?;
    sqlx::query_scalar::<_, i64>(
        "UPDATE giga_events SET queue_state=$2, attempts=attempts+1,
        updated_at=clock_timestamp(), lease_nonce=gen_random_uuid(),
        lease_until=clock_timestamp()+make_interval(secs => $3::integer)
        WHERE event_id=$1 AND queue_state=$4 RETURNING event_id",
    )
    .bind(id)
    .bind(to.as_str())
    .bind(LEASE_SECONDS)
    .bind(State::Pending.as_str())
    .fetch_one(db)
    .await?;

    Ok(transition)
}

async fn finish_event(
    db: &mut PgConnection,
    id: i64,
    event: Event,
    holder: Option<&str>,
) -> Result<(State, Transition), Error> {
    let receipt = step_queue(id.to_string(), State::Leased, event)?;
    let updated = sqlx::query(
        "UPDATE giga_events SET queue_state=$2, updated_at=clock_timestamp(),
        lease_nonce=NULL, lease_until=NULL WHERE event_id=$1 AND queue_state=$3
        AND ($4::text IS NULL OR (lease_nonce=$4::text::uuid AND lease_until>clock_timestamp()))",
    )
    .bind(id)
    .bind(receipt.0.as_str())
    .bind(State::Leased.as_str())
    .bind(holder)
    .execute(db)
    .await?;

    if updated.rows_affected() != 1 {
        return Err(Error::StaleLease);
    }

    Ok(receipt)
}

#[derive(Default)]
pub struct Claim {
    pub lease: Option<Lease>,
    /// Recovery can commit transitions even when no work remains to hand out.
    pub transitions: Vec<Transition>,
}

/// All requires House authorization from the Host.
#[derive(Clone, Copy)]
pub enum Scope<'a> {
    All,
    Room(&'a RoomKey),
}
impl<'a> Scope<'a> {
    pub(crate) fn room(self) -> Option<&'a str> {
        match self {
            Self::All => None,
            Self::Room(room) => Some(room.as_str()),
        }
    }
}

#[derive(Debug)]
pub struct QueueHealth {
    pub backlog: i64,
    pub dead_letter: i64,
    pub failure_streak: i64,
    /// Whole seconds since the oldest outstanding capture, absent for an empty backlog.
    pub oldest_age: Option<i64>,
}

fn terminal_states() -> Vec<&'static str> {
    let mut labels = Vec::new();
    for &(state, label) in State::NAMES {
        if is_purgable_by_maintenance(state) {
            labels.push(label);
        }
    }
    labels
}

impl Store {
    pub async fn list_purgable(
        &self,
        scope: Scope<'_>,
        limit: NonZeroU16,
    ) -> Result<Vec<i64>, Error> {
        Ok(sqlx::query_scalar(
            "SELECT event_id FROM giga_unreferenced_events
            WHERE ($1::text IS NULL OR room=$1) AND queue_state=ANY($2)
            ORDER BY event_id LIMIT $3",
        )
        .bind(scope.room())
        .bind(terminal_states())
        .bind(i64::from(limit.get()))
        .fetch_all(&self.pool)
        .await?)
    }

    /// Recheck eligibility at deletion. Attempts cascade; turn identities survive.
    pub async fn maintain(&self, scope: Scope<'_>, ids: &[i64]) -> Result<u64, Error> {
        let deleted = sqlx::query(
            "DELETE FROM giga_unreferenced_events
            WHERE ($1::text IS NULL OR room=$1) AND queue_state=ANY($2) AND event_id=ANY($3)",
        )
        .bind(scope.room())
        .bind(terminal_states())
        .bind(ids)
        .execute(&self.pool)
        .await?;

        Ok(deleted.rows_affected())
    }

    pub async fn health(&self, scope: Scope<'_>) -> Result<QueueHealth, Error> {
        let (backlog,dead_letter,failure_streak,oldest_age)=sqlx::query_as(
            "WITH scoped AS (
                SELECT event_id,queue_state,created_at,updated_at,queue_state IN ($2,$3) AS outstanding
                FROM giga_events WHERE ($1::text IS NULL OR room=$1) AND capture_key IS NOT NULL
             ) SELECT count(*) FILTER (WHERE outstanding), count(*) FILTER (WHERE queue_state=$4),
                count(*) FILTER (WHERE queue_state=$4 AND (updated_at,event_id) >
                    coalesce((SELECT row(updated_at,event_id) FROM scoped WHERE queue_state=$5
                              ORDER BY updated_at DESC,event_id DESC LIMIT 1),row('-infinity'::timestamptz,0::bigint))),
                floor(extract(epoch FROM statement_timestamp() - min(created_at) FILTER (WHERE outstanding)))::bigint
             FROM scoped")
            .bind(scope.room()).bind(State::Pending.as_str()).bind(State::Leased.as_str())
            .bind(State::DeadLetter.as_str()).bind(State::Done.as_str()).fetch_one(&self.pool).await?;

        Ok(QueueHealth {
            backlog,
            dead_letter,
            failure_streak,
            oldest_age,
        })
    }
}
