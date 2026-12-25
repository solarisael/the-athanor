use std::collections::HashSet;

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
        verify_hashes(&mut tx, &capture.sources).await?;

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
    pub async fn claim(&self, room: &RoomKey) -> Result<Option<Lease>, Error> {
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
            return Ok(None);
        };
        let mut state = State::parse(&state).ok_or(Error::InvalidState)?;

        if state == State::Leased {
            let event = if attempt >= MAX_ATTEMPTS {
                Event::Exhaust
            } else {
                Event::LeaseExpired
            };
            state = move_event(&mut tx, event_id, state, event, None).await?;
        }
        if state == State::DeadLetter {
            tx.commit().await?;
            return Ok(None);
        }

        move_event(&mut tx, event_id, state, Event::Lease, None).await?;
        let record = sqlx::query_as(
            "SELECT attempts, lease_nonce::text, payload FROM giga_events WHERE event_id = $1",
        )
        .bind(event_id)
        .fetch_one(&mut *tx)
        .await;

        // A malformed stored payload must not starve every subsequent job in this room.
        let (attempt, nonce, Json(sources)) = match record {
            Ok(row) => row,
            Err(sqlx::Error::ColumnDecode { .. }) => {
                move_event(&mut tx, event_id, State::Leased, Event::Exhaust, None).await?;
                tx.commit().await?;
                return Err(Error::InvalidState);
            }
            Err(error) => return Err(error.into()),
        };
        tx.commit().await?;
        Ok(Some(Lease {
            room: room.clone(),
            event_id,
            attempt,
            nonce,
            sources,
        }))
    }

    /// Settle only the live lease. Candidate inserts commit with queue completion.
    pub async fn settle(
        &self,
        room: &RoomKey,
        lease: Lease,
        settlement: Settlement,
    ) -> Result<State, Error> {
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
        let state = move_event(
            &mut tx,
            lease.event_id,
            State::Leased,
            event,
            Some(&lease.nonce),
        )
        .await?;
        tx.commit().await?;
        Ok(state)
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

    /// Purge terminal events without candidates and their attempt histories.
    /// Turn identities survive without private text.
    pub async fn purge(&self, room: &RoomKey, ids: &[i64]) -> Result<u64, Error> {
        let terminal: Vec<_> = State::NAMES
            .iter()
            .filter(|(state, _)| is_purgable_by_maintenance(*state))
            .map(|(_, label)| *label)
            .collect();
        let deleted = sqlx::query(
            "DELETE FROM giga_events e WHERE room = $1 AND event_id = ANY($2)
             AND queue_state = ANY($3) AND NOT EXISTS
                 (SELECT FROM giga_candidates c WHERE c.event_id = e.event_id)",
        )
        .bind(room.as_str())
        .bind(ids)
        .bind(terminal)
        .execute(&self.pool)
        .await?;
        Ok(deleted.rows_affected())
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

async fn verify_hashes(db: &mut PgConnection, sources: &[Source]) -> Result<(), Error> {
    let valid: bool = sqlx::query_scalar(
        "SELECT bool_and(encode(sha256(convert_to(item->>'text', 'UTF8')), 'hex') = item->>'sha256')
         FROM jsonb_array_elements($1) AS item",
    ).bind(Json(sources)).fetch_one(db).await?;
    if !valid {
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

async fn move_event(
    db: &mut PgConnection,
    id: i64,
    from: State,
    event: Event,
    holder: Option<&str>,
) -> Result<State, Error> {
    let (to, _) = step_queue(id.to_string(), from, event)?;
    let leasing = event == Event::Lease;
    let updated = sqlx::query(
        "UPDATE giga_events SET queue_state = $2, attempts = attempts + $3,
         lease_nonce = CASE WHEN $3 = 1 THEN gen_random_uuid() END,
         lease_until = CASE WHEN $3 = 1 THEN clock_timestamp() + make_interval(secs => $4::integer) END
         WHERE event_id = $1 AND queue_state = $5
           AND ($6::text IS NULL OR (lease_nonce = $6::text::uuid AND lease_until > clock_timestamp()))",
    )
    .bind(id)
    .bind(to.as_str())
    .bind(i32::from(leasing))
    .bind(LEASE_SECONDS)
    .bind(from.as_str())
    .bind(holder)
    .execute(db)
    .await?;

    if updated.rows_affected() != 1 {
        return Err(Error::StaleLease);
    }

    Ok(to)
}
