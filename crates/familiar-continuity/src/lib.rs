//! Opt-in persistent continuity for named familiars and bounded kitten-to-GIGA proposals.
//! Familiar continuity stays strictly isolated from parent `memories`, `canon`, and `orihon_units`,
//! and all upward promotion flows exclusively through the parent room's GIGA review queue.
#![forbid(unsafe_code)]

use akasha::documents;
use hearth::{StateAtom, machines::spirits::SpiritLifecycle};
use hearth_ids::{CommonsOrRoomKey, NonEmptyText, PositiveId, Rfc3339Timestamp, RoomKey, Slug};
use protocol::commands::library::{FamiliarNote, FamiliarNoteKind, SpellbookPage};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row, postgres::PgRow};
use uuid::Uuid;

pub const MAX_PROPOSALS_PER_BOOK: usize = 3;

fn kind_as_str(kind: FamiliarNoteKind) -> &'static str {
    match kind {
        FamiliarNoteKind::Craft => "craft",
        FamiliarNoteKind::Anamnesis => "anamnesis",
    }
}

fn parse_kind(raw: &str) -> Option<FamiliarNoteKind> {
    match raw {
        "craft" => Some(FamiliarNoteKind::Craft),
        "anamnesis" => Some(FamiliarNoteKind::Anamnesis),
        _ => None,
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("familiar continuity requires an active spirit")]
    InactiveSpirit,
    #[error("familiar is not opted into persistent continuity in this room's spellbook")]
    NotPersistent,
    #[error("per-task GIGA proposal cap reached for this book")]
    ProposalCapReached,
    #[error("familiar continuity storage error")]
    Storage(#[from] sqlx::Error),
}

pub async fn install(pool: &PgPool) -> sqlx::Result<()> {
    sqlx::raw_sql(include_str!("../sql/install.sql"))
        .execute(pool)
        .await?;
    Ok(())
}

/// Check whether `familiar_id` is declared with `persistent: true` in the room's effective spellbook.
pub async fn is_persistent(pool: &PgPool, room: &RoomKey, familiar_id: &str) -> Result<bool, Error> {
    let room_page = load_page(pool, &CommonsOrRoomKey::Room(room.clone())).await?;
    let house_page = load_page(pool, &CommonsOrRoomKey::Commons).await?;
    let needle = familiar_id.to_ascii_lowercase();

    for page in [room_page, house_page] {
        if let Some(found) = page.familiars.iter().flatten().find(|f| {
            f.id.as_str().eq_ignore_ascii_case(&needle)
                || f.omp_agent
                    .as_ref()
                    .is_some_and(|a| a.as_str().eq_ignore_ascii_case(&needle))
                || f.name.as_str().eq_ignore_ascii_case(&needle)
        }) {
            return Ok(found.persistent);
        }
    }
    Ok(false)
}

async fn load_page(pool: &PgPool, scope: &CommonsOrRoomKey) -> Result<SpellbookPage, Error> {
    let stored = documents::spellbook::<Value>(pool, scope)
        .await
        .map_err(|_| Error::InactiveSpirit)?;
    let Some(value) = stored else {
        return Ok(SpellbookPage::default());
    };
    Ok(serde_json::from_value(value).unwrap_or_default())
}

pub async fn write_note(
    pool: &PgPool,
    room: &RoomKey,
    familiar_id: &str,
    kind: FamiliarNoteKind,
    body: &str,
    project: Option<&Slug>,
) -> Result<PositiveId, Error> {
    if !is_persistent(pool, room, familiar_id).await? {
        return Err(Error::NotPersistent);
    }

    let mut tx = pool.begin().await?;
    require_active(&mut tx, room).await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO familiar_notes(room, familiar_id, kind, body, project)
         VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
    .bind(room.as_str())
    .bind(familiar_id)
    .bind(kind_as_str(kind))
    .bind(body)
    .bind(project.map(Slug::as_str))
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;

    PositiveId::parse(id).map_err(|e| Error::Storage(sqlx::Error::Decode(e.into())))
}

pub async fn read_notes(
    pool: &PgPool,
    room: &RoomKey,
    familiar_id: &str,
    limit: u16,
) -> Result<Vec<FamiliarNote>, Error> {
    let rows = sqlx::query(
        "SELECT id, kind, body, project, created_at FROM familiar_notes
         WHERE room=$1 AND familiar_id=$2 ORDER BY id DESC LIMIT $3",
    )
    .bind(room.as_str())
    .bind(familiar_id)
    .bind(i64::from(limit))
    .try_map(|row: PgRow| {
        let raw_id: i64 = row.try_get("id")?;
        let raw_kind: String = row.try_get("kind")?;
        let raw_project: Option<String> = row.try_get("project")?;
        Ok(FamiliarNote {
            id: PositiveId::parse(raw_id).map_err(|e| sqlx::Error::Decode(e.into()))?,
            kind: parse_kind(&raw_kind)
                .ok_or_else(|| sqlx::Error::Decode("invalid familiar note kind".into()))?,
            body: row.try_get("body")?,
            project: raw_project
                .map(Slug::parse)
                .transpose()
                .map_err(|e| sqlx::Error::Decode(e.into()))?,
            created_at: Rfc3339Timestamp::from_utc(row.try_get("created_at")?)
                .map_err(|e| sqlx::Error::Decode(e.into()))?,
        })
    })
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn prune_notes(
    pool: &PgPool,
    room: &RoomKey,
    familiar_id: &str,
    keep_latest: u16,
) -> Result<u64, Error> {
    let mut tx = pool.begin().await?;
    require_active(&mut tx, room).await?;
    let res = sqlx::query(
        "DELETE FROM familiar_notes
         WHERE room=$1 AND familiar_id=$2
           AND id NOT IN (
               SELECT id FROM familiar_notes
               WHERE room=$1 AND familiar_id=$2
               ORDER BY id DESC LIMIT $3
           )",
    )
    .bind(room.as_str())
    .bind(familiar_id)
    .bind(i64::from(keep_latest))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(res.rows_affected())
}

/// Submit a bounded, provenance-tagged GIGA candidate into the parent room's review queue.
/// Enforces `MAX_PROPOSALS_PER_BOOK` (3) per `(room, book_id)` atomically.
pub async fn propose_candidate(
    pool: &PgPool,
    room: &RoomKey,
    familiar_id: &str,
    book_id: &str,
    summary: &str,
    project: Option<&Slug>,
    evidence: Option<&str>,
) -> Result<(PositiveId, u8), Error> {
    let mut tx = pool.begin().await?;
    require_active(&mut tx, room).await?;

    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('familiar-proposal:' || $1 || ':' || $2, 0))")
        .bind(room.as_str())
        .bind(book_id)
        .execute(&mut *tx)
        .await?;

    let existing: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM familiar_proposals WHERE room=$1 AND book_id=$2",
    )
    .bind(room.as_str())
    .bind(book_id)
    .fetch_one(&mut *tx)
    .await?;

    if usize::try_from(existing).unwrap_or(usize::MAX) >= MAX_PROPOSALS_PER_BOOK {
        return Err(Error::ProposalCapReached);
    }

    let evidence_text = evidence.unwrap_or(summary);
    let sha = format!("{:x}", Sha256::digest(evidence_text.as_bytes()));
    let nonce = Uuid::new_v4();
    let proof_id = format!("familiar:{familiar_id}/book:{book_id}/{nonce}");
    let payload = json!([{
        "id": proof_id,
        "role": "user",
        "sha256": sha,
        "text": evidence_text,
    }]);
    let session = format!("familiar:{familiar_id}");
    let key = format!("{book_id}:{nonce}");

    let event_id: i64 = sqlx::query_scalar(
        "INSERT INTO giga_events(room, source_kind, payload, queue_state, capture_session, capture_key)
         VALUES ($1, 'conversation_window', $2, 'pending', $3, $4)
         RETURNING event_id",
    )
    .bind(room.as_str())
    .bind(payload)
    .bind(&session)
    .bind(&key)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE giga_events
         SET queue_state='leased', attempts=attempts+1,
             lease_nonce=gen_random_uuid(), lease_until=clock_timestamp() + INTERVAL '1 minute'
         WHERE event_id=$1",
    )
    .bind(event_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE giga_events SET queue_state='done', lease_nonce=NULL, lease_until=NULL WHERE event_id=$1",
    )
    .bind(event_id)
    .execute(&mut *tx)
    .await?;

    let tag = match project {
        Some(p) => format!("[familiar:{familiar_id} book:{book_id} project:{}] ", p.as_str()),
        None => format!("[familiar:{familiar_id} book:{book_id}] "),
    };
    let full_summary = format!("{tag}{summary}");
    let clipped: String = full_summary.chars().take(2048).collect();
    let proof_ids = vec![proof_id];

    let candidate_id: i64 = sqlx::query_scalar(
        "INSERT INTO giga_candidates(room, event_id, summary, proof_ids, review_state)
         VALUES ($1, $2, $3, $4, 'pending')
         RETURNING candidate_id",
    )
    .bind(room.as_str())
    .bind(event_id)
    .bind(&clipped)
    .bind(&proof_ids)
    .fetch_one(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO familiar_proposals(room, familiar_id, book_id, candidate_id, project)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(room.as_str())
    .bind(familiar_id)
    .bind(book_id)
    .bind(candidate_id)
    .bind(project.map(Slug::as_str))
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    let remaining = (MAX_PROPOSALS_PER_BOOK - 1).saturating_sub(existing as usize) as u8;
    let id = PositiveId::parse(candidate_id)
        .map_err(|e| Error::Storage(sqlx::Error::Decode(e.into())))?;
    Ok((id, remaining))
}

/// Render bounded persistent craft/anamnesis notes for a waking opted-in familiar.
pub async fn render_wake_notes(
    pool: &PgPool,
    room: &RoomKey,
    familiar_id: &str,
    project: Option<&Slug>,
    budget: usize,
) -> String {
    let Ok(true) = is_persistent(pool, room, familiar_id).await else {
        return String::new();
    };
    let Ok(notes) = read_notes(pool, room, familiar_id, 8).await else {
        return String::new();
    };
    let mut out = String::new();
    for note in notes {
        if let (Some(want), Some(have)) = (project, note.project.as_ref())
            && want != have
        {
            continue;
        }
        let header = if out.is_empty() {
            format!("\n\n## Familiar continuity ({familiar_id})\n")
        } else {
            String::new()
        };
        let line = format!("{header}- [{}] {}\n", kind_as_str(note.kind), note.body.trim());
        if out.len().saturating_add(line.len()) > budget {
            break;
        }
        out.push_str(&line);
    }
    out
}

async fn require_active(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    room: &RoomKey,
) -> Result<(), Error> {
    sqlx::query("SELECT 1 FROM spirits WHERE room=$1 AND status=$2 FOR SHARE")
        .bind(room.as_str())
        .bind(SpiritLifecycle::Active.as_str())
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(Error::InactiveSpirit)?;
    Ok(())
}

/// Normalize a familiar identifier cleanly without losing callers' canonical key.
pub fn normalize_id(raw: &NonEmptyText<128>) -> &str {
    raw.as_str()
}
