//! Durable Hallway messages and recipient-scoped Knock delivery.

use crate::Room;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use hearth::machines::{StateAtom, Transition, hallway_knock as machine};
use hearth_ids::{Slug, UuidLower};
use machine::{HallwayKnockStatus as Status, KnockEvent as Event};
use protocol::commands::hallway::{HallwayKnockCreate, HallwayKnockStep, HallwayPost};
use sqlx::PgPool;
use uuid::Uuid;

#[derive(Debug, sqlx::FromRow)]
pub struct Message {
    pub sequence: i64,
    pub hallway: String,
    pub from_room: String,
    pub thread: Option<String>,
    pub body: String,
}

/// Provisioning owns channel membership. Posting cannot create or join a channel.
pub async fn post(room: &Room<'_>, request_id: UuidLower, post: &HallwayPost) -> Result<Message> {
    let mut tx = room.pool.begin().await?;
    let hallway = post.hallway.as_str();
    let sender = room.key.as_str();
    let thread = post.thread.as_ref().map(Slug::as_str);
    let body = post.body.as_str();
    let reply_to = post.reply_to.map(|id| id.get());
    let id = request_id.into_inner();

    // Serialize sequence allocation through commit so a reader's cursor cannot skip a late commit.
    sqlx::query_scalar::<_, String>(
        "SELECT c.hallway FROM hallway_channels c JOIN hallway_members m USING (hallway)
         JOIN spirits s ON s.room=m.room AND s.status='active'
         WHERE c.hallway=$1 AND m.room=$2 FOR UPDATE OF c FOR SHARE OF m,s",
    )
    .bind(hallway)
    .bind(sender)
    .fetch_optional(&mut *tx)
    .await?
    .context("hallway membership required")?;

    sqlx::query(
        "INSERT INTO hallway_messages (hallway, from_room, request_id, thread, body, reply_to)
         SELECT $1,$2,$3,$4,$5,$6::bigint
         WHERE $6 IS NULL OR EXISTS (SELECT FROM hallway_messages
             WHERE sequence=$6 AND hallway=$1)
         ON CONFLICT (from_room, request_id) DO NOTHING",
    )
    .bind(hallway)
    .bind(sender)
    .bind(id)
    .bind(thread)
    .bind(body)
    .bind(reply_to)
    .execute(&mut *tx)
    .await?;

    let message = sqlx::query_as(
        "SELECT sequence, hallway, from_room, thread, body FROM hallway_messages
         WHERE hallway=$1 AND from_room=$2 AND request_id=$3
           AND thread IS NOT DISTINCT FROM $4 AND body=$5 AND reply_to IS NOT DISTINCT FROM $6",
    )
    .bind(hallway)
    .bind(sender)
    .bind(id)
    .bind(thread)
    .bind(body)
    .bind(reply_to)
    .fetch_optional(&mut *tx)
    .await?
    .context("hallway post retry identity conflicts")?;

    tx.commit().await?;
    Ok(message)
}

async fn require_admission(tx: &mut sqlx::PgConnection, sender: &str, target: &str) -> Result<()> {
    sqlx::query(
        "SELECT 1 FROM active_hallway_knock_admission
         WHERE from_room=$1 AND to_room=$2 FOR SHARE",
    )
    .bind(sender)
    .bind(target)
    .fetch_optional(tx)
    .await?
    .context("knock admission denied")?;

    Ok(())
}

/// An admitted retry returns the original knock ID without extending its lifetime.
pub async fn create_knock(
    room: &Room<'_>,
    id: UuidLower,
    command: &HallwayKnockCreate,
    swept: &mut Vec<Transition>,
) -> Result<UuidLower> {
    swept.extend(expire_overdue(room.pool).await?);
    let mut tx = room.pool.begin().await?;
    let sender = room.key.as_str();
    let target = command.target_room.as_str();
    let prompt = command.prompt.as_str();
    let ttl = i64::from(command.ttl_secs.get());
    let sequence = command.message_sequence.map(|id| id.get());

    // Lock both rooms and the grant before starting the TTL or looking up a retry.
    require_admission(&mut tx, sender, target).await?;

    if let Some(seq) = sequence {
        require_shared_letter(&mut tx, seq, sender, target).await?;
    }

    let inserted = sqlx::query(
        "INSERT INTO hallway_knocks (knock_id, from_room, to_room, prompt, created_at, expires_at, message_sequence)
         VALUES ($1,$2,$3,$4,statement_timestamp(),
                 statement_timestamp() + $5::bigint * interval '1 second', $6)
         ON CONFLICT (knock_id) DO NOTHING",
    )
    .bind(id.into_inner())
    .bind(sender)
    .bind(target)
    .bind(prompt)
    .bind(ttl)
    .bind(sequence)
    .execute(&mut *tx)
    .await?;

    if inserted.rows_affected() == 0 {
        sqlx::query(
            "SELECT 1 FROM hallway_knocks WHERE knock_id=$1 AND from_room=$2 AND to_room=$3
               AND message_sequence IS NOT DISTINCT FROM $6 AND prompt=$4
               AND expires_at=created_at + $5::bigint * interval '1 second'",
        )
        .bind(id.into_inner())
        .bind(sender)
        .bind(target)
        .bind(prompt)
        .bind(ttl)
        .bind(sequence)
        .fetch_optional(&mut *tx)
        .await?
        .context("knock retry identity conflicts")?;
    }

    tx.commit().await?;
    Ok(id)
}

async fn require_shared_letter(
    tx: &mut sqlx::PgConnection,
    sequence: i64,
    sender: &str,
    target: &str,
) -> Result<()> {
    sqlx::query(
        "SELECT 1 FROM hallway_messages m JOIN hallway_members recipient USING (hallway)
         WHERE m.sequence=$1 AND m.from_room=$2 AND recipient.room=$3 FOR SHARE OF recipient",
    )
    .bind(sequence)
    .bind(sender)
    .bind(target)
    .fetch_optional(tx)
    .await?
    .context("knock requires a shared letter by the sender")?;

    Ok(())
}

/// An unsettled claim can be recovered after 30 seconds. A started Knock is never redelivered.
/// The claim token is a capability; do not log or publish it.
pub struct Delivery {
    pub knock_id: UuidLower,
    pub from_room: String,
    pub prompt: String,
    pub letter: Option<Message>,
    pub expires_at: DateTime<Utc>,
    pub claim_token: UuidLower,
    pub transition: Transition,
}

async fn linked_letter(
    tx: &mut sqlx::PgConnection,
    sequence: i64,
    recipient: &str,
    sender: &str,
) -> Result<Message> {
    Ok(sqlx::query_as(
        "SELECT m.sequence,m.hallway,m.from_room,m.thread,m.body FROM hallway_messages m
         JOIN hallway_members recipient USING (hallway)
         WHERE m.sequence=$1 AND recipient.room=$2 AND m.from_room=$3 FOR SHARE OF recipient",
    )
    .bind(sequence)
    .bind(recipient)
    .bind(sender)
    .fetch_one(tx)
    .await?)
}

/// Poll the authenticated recipient's queue, optionally for a specific Knock.
pub async fn claim_knock(
    room: &Room<'_>,
    id: Option<UuidLower>,
    swept: &mut Vec<Transition>,
) -> Result<Option<Delivery>> {
    swept.extend(expire_overdue(room.pool).await?);
    let mut tx = room.pool.begin().await?;
    let candidate = sqlx::query_as::<_, (Uuid, String, String, String, DateTime<Utc>, Option<i64>)>(
        "SELECT k.knock_id,k.status,k.from_room,k.prompt,k.expires_at,k.message_sequence FROM hallway_knocks k
         JOIN active_hallway_knock_admission a USING (to_room, from_room)
         WHERE k.to_room=$1 AND ($2::uuid IS NULL OR k.knock_id=$2)
           AND k.expires_at>clock_timestamp()
           AND (k.status='pending' OR (k.status='claimed'
                AND coalesce(k.claim_until, k.created_at)<=clock_timestamp()))
         ORDER BY k.created_at,k.knock_id LIMIT 1
         FOR UPDATE OF k SKIP LOCKED FOR SHARE OF a",
    )
    .bind(room.key.as_str())
    .bind(id.map(UuidLower::into_inner))
    .fetch_optional(&mut *tx)
    .await?;

    let Some((id, status, from_room, prompt, expires_at, sequence)) = candidate else {
        return Ok(None);
    };

    let (next, transition) = step(id, &status, Event::Claim)?;
    let token: Uuid = sqlx::query_scalar(
        "UPDATE hallway_knocks SET status=$2, claim_token=gen_random_uuid(),
         claim_until=least(expires_at,clock_timestamp()+interval '30 seconds')
         WHERE knock_id=$1 AND expires_at>clock_timestamp() RETURNING claim_token",
    )
    .bind(id)
    .bind(next.as_str())
    .fetch_optional(&mut *tx)
    .await?
    .context("knock expired before claim")?;

    let letter = match sequence {
        Some(seq) => Some(linked_letter(&mut tx, seq, room.key.as_str(), &from_room).await?),
        None => None,
    };
    let delivery = Delivery {
        letter,
        knock_id: UuidLower::parse(&id.to_string())?,
        from_room,
        prompt,
        expires_at,
        claim_token: UuidLower::parse(&token.to_string())?,
        transition,
    };
    tx.commit().await?;
    Ok(Some(delivery))
}

/// Only a new move by the current holder returns a transition. Repeated settlements
/// are refused, not reported as fresh moves. Revocation bars starting a turn but
/// does not prevent its holder from recording completion or failure.
pub async fn settle_knock(
    room: &Room<'_>,
    token: UuidLower,
    command: &HallwayKnockStep,
    swept: &mut Vec<Transition>,
) -> Result<Transition> {
    if matches!(command.event, Event::Claim | Event::Expire) {
        anyhow::bail!("not a knock settlement event");
    }
    swept.extend(expire_overdue(room.pool).await?);
    let mut tx = room.pool.begin().await?;
    let id = command.knock_id.into_inner();
    let (status, sender): (String, String) = sqlx::query_as(
        "SELECT k.status,k.from_room FROM hallway_knocks k JOIN spirits recipient ON recipient.room=k.to_room
         WHERE k.knock_id=$1 AND k.to_room=$2 AND k.claim_token=$3 AND recipient.status='active'
         FOR UPDATE OF k FOR SHARE OF recipient",
    )
    .bind(id)
    .bind(room.key.as_str())
    .bind(token.into_inner())
    .fetch_optional(&mut *tx)
    .await?
    .context("knock claim not held")?;

    let (next, transition) = step(id, &status, command.event)?;

    if next == Status::Started {
        require_admission(&mut tx, &sender, room.key.as_str()).await?;
    }

    sqlx::query_scalar::<_, Uuid>(
        "UPDATE hallway_knocks SET status=$2 WHERE knock_id=$1 AND expires_at>clock_timestamp()
           AND (status='started' OR claim_until>clock_timestamp()) RETURNING knock_id",
    )
    .bind(id)
    .bind(next.as_str())
    .fetch_optional(&mut *tx)
    .await?
    .context("knock or claim expired before settlement")?;
    tx.commit().await?;
    Ok(transition)
}

/// Close all unlocked overdue knocks in a separate transaction, even if the caller
/// later refuses its own request. A holder must check its deadline again after locking.
pub async fn expire_overdue(pool: &PgPool) -> Result<Vec<Transition>> {
    let mut tx = pool.begin().await?;
    let overdue: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT knock_id,status FROM hallway_knocks WHERE status IN ('pending','claimed','started')
           AND expires_at<=statement_timestamp()
         ORDER BY expires_at,knock_id FOR UPDATE SKIP LOCKED",
    )
    .fetch_all(&mut *tx)
    .await?;

    let mut transitions = Vec::with_capacity(overdue.len());
    let mut ids = Vec::with_capacity(overdue.len());
    let mut statuses = Vec::with_capacity(overdue.len());

    for (id, status) in overdue {
        let (next, transition) = step(id, &status, Event::Expire)?;
        ids.push(id);
        statuses.push(next.as_str());
        transitions.push(transition);
    }

    if !ids.is_empty() {
        sqlx::query(
            "UPDATE hallway_knocks k SET status=expired.status
             FROM unnest($1::uuid[], $2::text[]) AS expired(id,status)
             WHERE k.knock_id=expired.id",
        )
        .bind(ids)
        .bind(statuses)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;
    Ok(transitions)
}

fn step(id: Uuid, status: &str, event: Event) -> Result<(Status, Transition)> {
    let status = Status::parse(status).context("invalid stored knock status")?;
    machine::step(id.to_string(), status, event).map_err(|error| anyhow::anyhow!("{error:?}"))
}
