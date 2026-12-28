//! Opt-in persistent continuity for named familiars and bounded kitten-to-GIGA proposals.
//! Familiar continuity stays strictly isolated from parent `memories`, `canon`, and `orihon_units`,
//! and all upward promotion flows exclusively through the parent room's GIGA review queue.
#![forbid(unsafe_code)]

pub mod spellbook;

use hearth::{StateAtom, machines::spirits::SpiritLifecycle};
use hearth_ids::{PositiveId, Rfc3339Timestamp, RoomKey, Slug};
use protocol::{
    Failure, FailureClass,
    commands::library::{FamiliarNote, FamiliarNoteKind},
};
use serde_json::json;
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
    #[error("the stored spellbook page is not valid")]
    InvalidPage(&'static str),
    #[error("the familiar name matches more than one spellbook entry")]
    Ambiguous,
    #[error("familiar spellbook storage error")]
    PageStorage(#[from] akasha::Error),
    #[error("familiar continuity storage error")]
    Storage(#[from] sqlx::Error),
}

impl Error {
    pub fn failure(self) -> Failure {
        let (class, code) = match self {
            Self::InactiveSpirit => (FailureClass::Forbidden, "active_spirit_required"),
            Self::NotPersistent => (FailureClass::Forbidden, "familiar_not_persistent"),
            Self::ProposalCapReached => (FailureClass::PreconditionFailed, "proposal_cap_reached"),
            Self::InvalidPage(code) => (FailureClass::PreconditionFailed, code),
            Self::Ambiguous => (FailureClass::Conflict, "ambiguous_familiar"),
            Self::Storage(_) | Self::PageStorage(_) => (FailureClass::Internal, "storage_failed"),
        };
        Failure::new(class, code, "dispatch", self.to_string())
    }
}

pub async fn install(pool: &PgPool) -> sqlx::Result<()> {
    sqlx::raw_sql(include_str!("../sql/install.sql"))
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn write_note(
    pool: &PgPool,
    room: &RoomKey,
    familiar_id: &str,
    kind: FamiliarNoteKind,
    body: &str,
    project: Option<&Slug>,
) -> Result<PositiveId, Error> {
    let familiar = spellbook::resolve(pool, room, familiar_id)
        .await?
        .filter(|f| f.persistent)
        .ok_or(Error::NotPersistent)?;

    let mut tx = pool.begin().await?;
    require_active(&mut tx, room).await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO familiar_notes(room, familiar_id, kind, body, project)
         VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
    .bind(room.as_str())
    .bind(familiar.id.as_str())
    .bind(kind_as_str(kind))
    .bind(body)
    .bind(project.map(Slug::as_str))
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;

    PositiveId::parse(id).map_err(|e| Error::Storage(sqlx::Error::Decode(e.into())))
}

pub struct NotePage {
    pub persistent: bool,
    pub notes: Vec<FamiliarNote>,
    pub more: bool,
}

pub async fn read_notes(
    pool: &PgPool,
    room: &RoomKey,
    familiar_id: &str,
    before: Option<PositiveId>,
    limit: u16,
) -> Result<NotePage, Error> {
    // Notes outlive their spellbook entry. The room can still read and prune them by id.
    let familiar = spellbook::resolve(pool, room, familiar_id).await?;
    let persistent = familiar.as_ref().is_some_and(|f| f.persistent);
    let familiar_id = familiar.as_ref().map_or(familiar_id, |f| f.id.as_str());
    // Bound database work as well as the wire page. The fixed allowance covers
    // field names, id, kind, timestamp and punctuation; the body is JSON-escaped.
    let limit = i64::from(limit.min(128));
    let mut more = false;
    let notes = sqlx::query(
        "WITH page AS (
             SELECT id, kind, body, project, created_at FROM familiar_notes
             WHERE room=$1 AND familiar_id=$2 AND ($3::bigint IS NULL OR id < $3)
             ORDER BY id DESC LIMIT $4
         ), sized AS (
             SELECT *, sum(octet_length(to_json(body)::text) + coalesce(octet_length(project),0) + 192)
                          OVER newest AS bytes, lead(id) OVER newest IS NOT NULL AS more
             FROM page WINDOW newest AS (ORDER BY id DESC)
         )
         SELECT id, kind, body, project, created_at, more FROM sized
         WHERE bytes <= 262144 ORDER BY id DESC LIMIT $5",
    )
    .bind(room.as_str())
    .bind(familiar_id)
    .bind(before.map(PositiveId::get))
    .bind(limit + 1)
    .bind(limit)
    .try_map(|row: PgRow| {
        more = row.try_get("more")?;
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
    Ok(NotePage {
        persistent,
        notes,
        more,
    })
}

pub async fn prune_notes(
    pool: &PgPool,
    room: &RoomKey,
    familiar_id: &str,
    keep_latest: u16,
) -> Result<u64, Error> {
    let familiar = spellbook::resolve(pool, room, familiar_id).await?;
    let familiar_id = familiar.as_ref().map_or(familiar_id, |f| f.id.as_str());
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
    let familiar = spellbook::resolve(pool, room, familiar_id).await?;
    let familiar_id = familiar.as_ref().map_or(familiar_id, |f| f.id.as_str());
    let mut tx = pool.begin().await?;
    // The count must see earlier lock holders' commits even on a REPEATABLE READ database.
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    require_active(&mut tx, room).await?;

    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('familiar-proposal:' || $1 || ':' || $2, 0))")
        .bind(room.as_str())
        .bind(book_id)
        .execute(&mut *tx)
        .await?;

    let existing: i64 =
        sqlx::query_scalar("SELECT count(*) FROM familiar_proposals WHERE room=$1 AND book_id=$2")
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
    let proof_id = format!("familiar:{nonce}");
    let payload = json!([{
        "id": proof_id,
        "role": "assistant",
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

    let project_tag =
        project.map_or_else(String::new, |p| format!(" project:{}", label(p.as_str())));
    let full_summary = format!(
        "[familiar:{} book:{}{project_tag}] {summary}",
        label(familiar_id),
        label(book_id),
    );
    let proof_ids = [proof_id];

    let candidate_id: i64 = sqlx::query_scalar(
        "INSERT INTO giga_candidates(room, event_id, summary, proof_ids, review_state)
         VALUES ($1, $2, $3, $4, 'pending')
         RETURNING candidate_id",
    )
    .bind(room.as_str())
    .bind(event_id)
    .bind(&full_summary)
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

// Three labels of at most 72 scalars leave the full 1,800-scalar summary inside 2,048.
// Delimiters in free-form names must not be confused with tag syntax.
fn label(value: &str) -> String {
    value
        .chars()
        .take(72)
        .map(|c| match c {
            '[' | ']' | ':' => '_',
            c if c.is_whitespace() => '_',
            c => c,
        })
        .collect()
}

/// Render bounded persistent craft/anamnesis notes for a waking opted-in familiar.
pub async fn render_wake_notes(
    pool: &PgPool,
    room: &RoomKey,
    familiar_id: &str,
    project: Option<&Slug>,
    budget: usize,
) -> String {
    let Ok(Some(familiar)) = spellbook::resolve(pool, room, familiar_id).await else {
        return String::new();
    };

    if !familiar.persistent {
        return String::new();
    }

    let rows = sqlx::query_as::<_, (String, String)>(
        "SELECT kind, body FROM familiar_notes WHERE room=$1 AND familiar_id=$2
           AND (project IS NULL OR project=$3) AND octet_length(body) <= $4
         ORDER BY id DESC LIMIT 8",
    )
    .bind(room.as_str())
    .bind(familiar.id.as_str())
    .bind(project.map(Slug::as_str))
    .bind(i64::try_from(budget).unwrap_or(i64::MAX))
    .fetch_all(pool)
    .await;

    let Ok(rows) = rows else {
        return String::new();
    };

    let header = format!("\n\n## Familiar continuity ({familiar_id})\n");
    let mut out = String::new();

    for (kind, body) in rows {
        let prefix = if out.is_empty() { header.as_str() } else { "" };
        let body = body.trim();

        if out.len() + prefix.len() + kind.len() + body.len() + 6 <= budget {
            out.push_str(prefix);
            out.push_str("- [");
            out.push_str(&kind);
            out.push_str("] ");
            out.push_str(body);
            out.push('\n');
        }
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
