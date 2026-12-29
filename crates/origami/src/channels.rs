//! Who may open a Hallway, and what each room has read in it.

use crate::{Room, hallways::Message};
use chrono::{DateTime, Utc};
use hearth_ids::{RoomKey, Slug};
use protocol::commands::commons::{HallwayCreate, HallwayRead};
use sqlx::PgConnection;
use uuid::Uuid;

#[derive(Debug)]
pub enum Error {
    /// The room has no active spirit, has not joined, or was not invited to join.
    AccessDenied,
    /// The Hallway exists with other rooms or without this one.
    NameTaken,
    UnknownRoom,
    InvalidInput(&'static str),
    Storage(sqlx::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Storage(_) => f.write_str("hallway storage operation failed"),
            other => write!(f, "hallway request refused: {other:?}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        Self::Storage(error)
    }
}

// The share lock keeps a retirement from committing while the caller's transaction is open.
async fn hold_active_spirit(tx: &mut PgConnection, room: &Room<'_>) -> Result<(), Error> {
    sqlx::query("SELECT 1 FROM spirits WHERE room=$1 AND status='active' FOR SHARE")
        .bind(room.key.as_str())
        .fetch_optional(tx)
        .await?
        .ok_or(Error::AccessDenied)?;
    Ok(())
}

/// Open a Hallway with the caller inside. An exact retry succeeds; a different room list does not.
pub async fn create(room: &Room<'_>, request: &HallwayCreate) -> Result<(), Error> {
    if !(1..=32).contains(&request.allowed_rooms.len()) {
        return Err(Error::InvalidInput("Name between 1 and 32 allowed rooms"));
    }

    let hallway = request.hallway.as_str();
    let caller = room.key.as_str();
    let invited: Vec<_> = request.allowed_rooms.iter().map(RoomKey::as_str).collect();
    let mut tx = room.pool.begin().await?;

    hold_active_spirit(&mut tx, room).await?;

    let opened =
        sqlx::query("INSERT INTO hallway_channels (hallway) VALUES ($1) ON CONFLICT DO NOTHING")
            .bind(hallway)
            .execute(&mut *tx)
            .await?;

    if opened.rows_affected() == 1 {
        enter(&mut tx, hallway, caller).await?;
        sqlx::query(
            "INSERT INTO hallway_invitations (hallway, room)
             SELECT DISTINCT $1::text, room FROM unnest($2::text[]) room WHERE room<>$3",
        )
        .bind(hallway)
        .bind(invited)
        .bind(caller)
        .execute(&mut *tx)
        .await
        .map_err(unknown_room)?;
    } else {
        let same: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM hallway_members WHERE hallway=$1 AND room=$3)
                AND ARRAY(SELECT room FROM hallway_invitations WHERE hallway=$1 ORDER BY room)
                  = ARRAY(SELECT DISTINCT room FROM unnest($2::text[]) room WHERE room<>$3 ORDER BY room)",
        )
        .bind(hallway)
        .bind(invited)
        .bind(caller)
        .fetch_one(&mut *tx)
        .await?;

        if !same {
            return Err(Error::NameTaken);
        }
    }

    tx.commit().await?;
    Ok(())
}

/// Accept a standing invitation. A room already inside may join again.
pub async fn join(room: &Room<'_>, hallway: &Slug) -> Result<(), Error> {
    let mut tx = room.pool.begin().await?;

    hold_active_spirit(&mut tx, room).await?;

    sqlx::query_scalar::<_, String>(
        "SELECT room FROM hallway_invitations WHERE hallway=$1 AND room=$2
         UNION SELECT room FROM hallway_members WHERE hallway=$1 AND room=$2",
    )
    .bind(hallway.as_str())
    .bind(room.key.as_str())
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(Error::AccessDenied)?;

    enter(&mut tx, hallway.as_str(), room.key.as_str()).await?;
    tx.commit().await?;
    Ok(())
}

async fn enter(tx: &mut PgConnection, hallway: &str, room: &str) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO hallway_members (hallway, room) VALUES ($1,$2) ON CONFLICT DO NOTHING",
    )
    .bind(hallway)
    .bind(room)
    .execute(tx)
    .await?;
    Ok(())
}

pub struct Page {
    pub messages: Vec<Message>,
    pub more: bool,
}

/// Read unacknowledged messages, or history after an explicit sequence.
/// An acknowledgement commits before the page leaves the House.
pub async fn read(room: &Room<'_>, request: &HallwayRead) -> Result<Page, Error> {
    // History can start past unread messages, so acknowledging it would hide them.
    if request.acknowledge && request.after.is_some() {
        return Err(Error::InvalidInput(
            "Acknowledge an unread page, not one read with `after`",
        ));
    }

    let hallway = request.hallway.as_str();
    let limit = request.limit.map_or(50, |n| usize::from(n.get()));
    let mut tx = room.pool.begin().await?;

    sqlx::query_scalar::<_, String>(
        "SELECT m.hallway FROM hallway_members m JOIN spirits s ON s.room=m.room
         WHERE m.hallway=$1 AND m.room=$2 AND s.status='active' FOR SHARE OF m,s",
    )
    .bind(hallway)
    .bind(room.key.as_str())
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(Error::AccessDenied)?;

    let mut messages: Vec<Message> = sqlx::query_as(
        "SELECT m.sequence, m.hallway, m.from_room, m.thread, m.body
         FROM hallway_messages m LEFT JOIN hallway_read_positions p
           ON p.hallway=m.hallway AND p.room=$2 AND p.thread=coalesce(m.thread,'')
         WHERE m.hallway=$1 AND ($3::text IS NULL OR m.thread=$3)
           AND m.sequence > coalesce($4::bigint, p.sequence, 0)
           AND ($4 IS NOT NULL OR (m.from_room<>$2 AND NOT EXISTS (
               SELECT FROM hallway_letter_receipts r WHERE r.room=$2 AND r.sequence=m.sequence)))
         ORDER BY m.sequence LIMIT $5",
    )
    .bind(hallway)
    .bind(room.key.as_str())
    .bind(request.thread.as_ref().map(|thread| thread.as_str()))
    .bind(request.after.map(|n| i64::try_from(n).unwrap_or(i64::MAX)))
    .bind(limit as i64 + 1)
    .fetch_all(&mut *tx)
    .await?;

    let more = messages.len() > limit;
    messages.truncate(limit);

    if request.acknowledge {
        acknowledge(&mut tx, room, hallway, &messages).await?;
    }

    tx.commit().await?;
    Ok(Page { messages, more })
}

// Positions are per thread, so reading one thread leaves the others unread.
async fn acknowledge(
    tx: &mut PgConnection,
    room: &Room<'_>,
    hallway: &str,
    messages: &[Message],
) -> Result<(), Error> {
    let read: Vec<i64> = messages.iter().map(|message| message.sequence).collect();

    sqlx::query(
        "INSERT INTO hallway_read_positions AS p (hallway, room, thread, sequence)
         SELECT $1::text, $2::text, coalesce(thread,''), max(sequence) FROM hallway_messages
         WHERE hallway=$1 AND sequence=ANY($3) GROUP BY 3
         ON CONFLICT (hallway, room, thread)
         DO UPDATE SET sequence=greatest(p.sequence, EXCLUDED.sequence)",
    )
    .bind(hallway)
    .bind(room.key.as_str())
    .bind(read)
    .execute(tx)
    .await?;
    Ok(())
}

#[derive(Debug, sqlx::FromRow)]
pub struct Summary {
    pub hallway: String,
    pub joined: bool,
    pub unread: i64,
    pub latest_sequence: Option<i64>,
}

/// Every Hallway this room is in or invited to. Looking acknowledges nothing.
pub async fn inbox(room: &Room<'_>) -> Result<Vec<Summary>, Error> {
    let mut tx = room.pool.begin().await?;

    hold_active_spirit(&mut tx, room).await?;

    let summaries = sqlx::query_as(
        "SELECT h.hallway, h.joined,
                count(m.sequence) FILTER
                  (WHERE m.from_room<>$1 AND m.sequence>coalesce(p.sequence,0)
                   AND NOT EXISTS (SELECT FROM hallway_letter_receipts r
                                   WHERE r.room=$1 AND r.sequence=m.sequence)) AS unread,
                max(m.sequence) AS latest_sequence
         FROM (SELECT hallway, bool_or(joined) AS joined FROM (
                 SELECT hallway, true AS joined FROM hallway_members WHERE room=$1
                 UNION ALL SELECT hallway, false FROM hallway_invitations WHERE room=$1
               ) doors GROUP BY hallway) h
         LEFT JOIN hallway_messages m ON m.hallway=h.hallway
         LEFT JOIN hallway_read_positions p
           ON p.hallway=h.hallway AND p.room=$1 AND p.thread=coalesce(m.thread,'')
         GROUP BY h.hallway, h.joined ORDER BY h.hallway",
    )
    .bind(room.key.as_str())
    .fetch_all(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(summaries)
}

#[derive(Debug, sqlx::FromRow)]
pub struct WaitingKnock {
    pub knock_id: Uuid,
    pub from_room: String,
    pub expires_at: DateTime<Utc>,
}

/// Live knocks this room could claim now. The prompt stays with the claim.
pub async fn waiting_knocks(room: &Room<'_>) -> Result<Vec<WaitingKnock>, Error> {
    let knocks = sqlx::query_as(
        "SELECT k.knock_id, k.from_room, k.expires_at FROM hallway_knocks k
         JOIN active_hallway_knock_admission a USING (to_room, from_room)
         WHERE k.to_room=$1 AND k.expires_at>clock_timestamp()
           AND (k.status='pending' OR (k.status='claimed'
                AND coalesce(k.claim_until, k.created_at)<=clock_timestamp()))
         ORDER BY k.created_at, k.knock_id LIMIT 100",
    )
    .bind(room.key.as_str())
    .fetch_all(room.pool)
    .await?;
    Ok(knocks)
}

/// Set the caller's standing admission for one other room.
pub async fn set_knock_admission(
    room: &Room<'_>,
    sender: &RoomKey,
    allow: bool,
) -> Result<(), Error> {
    if room.key == sender {
        return Err(Error::InvalidInput("A room cannot knock on itself"));
    }

    sqlx::query_scalar::<_, String>(
        "WITH recipient AS (
             SELECT room FROM spirits WHERE room=$1 AND status='active' FOR SHARE
         ), revoked AS (
             DELETE FROM hallway_knock_admission USING recipient
             WHERE to_room=recipient.room AND from_room=$2 AND NOT $3
         ), granted AS (
             INSERT INTO hallway_knock_admission (to_room, from_room)
             SELECT room,$2 FROM recipient WHERE $3 ON CONFLICT DO NOTHING
         ) SELECT room FROM recipient",
    )
    .bind(room.key.as_str())
    .bind(sender.as_str())
    .bind(allow)
    .fetch_optional(room.pool)
    .await
    .map_err(unknown_room)?
    .ok_or(Error::AccessDenied)?;
    Ok(())
}

fn unknown_room(error: sqlx::Error) -> Error {
    match error.as_database_error() {
        Some(database) if database.is_foreign_key_violation() => Error::UnknownRoom,
        _ => Error::Storage(error),
    }
}
