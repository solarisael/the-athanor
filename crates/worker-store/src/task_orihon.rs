//! Task-bounded ephemeral Orihon archives scoped to `(room, book_id)`.
//! Reuses `orihon::Archive` + `orihon_fold::ExtractiveCondenser` ($0 LLM cost)
//! and stays strictly isolated from the parent room's `orihon_units`.
use std::{future::Future, pin::Pin};

use anyhow::{Result, bail};
use hearth::machines::orihon::OrihonMode;
use hearth_ids::RoomKey;
use orihon::{Archive, Entry, Key};
use orihon_fold::{ExtractiveCondenser, FoldView, Record, fold_view, record_unit};
use sqlx::PgPool;

pub const DEFAULT_TTL_DAYS: i64 = 14;
/// Stay append-only (Log) below this turn count so short kittens keep ~95% prompt cache reuse.
pub const DEFAULT_FOLD_THRESHOLD: u64 = 20;

pub struct TaskArchive<'a> {
    pool: &'a PgPool,
    room: &'a RoomKey,
    book_id: &'a str,
    retain: Option<bool>,
    ttl_days: i64,
}

impl<'a> TaskArchive<'a> {
    pub fn new(pool: &'a PgPool, room: &'a RoomKey, book_id: &'a str) -> Self {
        Self {
            pool,
            room,
            book_id,
            retain: None,
            ttl_days: DEFAULT_TTL_DAYS,
        }
    }

    pub fn with_retain(mut self, retain: Option<bool>) -> Self {
        self.retain = retain;
        self
    }

    pub fn with_ttl_days(mut self, ttl_days: i64) -> Self {
        self.ttl_days = ttl_days;
        self
    }

    fn load_entry<'b>(&'b self, key: Key) -> Pin<Box<dyn Future<Output = Result<Entry>> + Send + 'b>> {
        Box::pin(async move {
            let room = self.room.as_str();
            let (text, digest): (String, String) = match key {
                Key::Unit(seq) => sqlx::query_as(
                    "SELECT body, sha256 FROM worker_orihon_units
                     WHERE room=$1 AND book_id=$2 AND unit_seq=$3",
                )
                .bind(room)
                .bind(self.book_id)
                .bind(i64::try_from(seq)?)
                .fetch_one(self.pool)
                .await?,
                Key::Node(span) => sqlx::query_as(
                    "SELECT summary, sha256 FROM worker_orihon_nodes
                     WHERE room=$1 AND book_id=$2 AND level=$3 AND start_seq=$4 AND end_seq=$5",
                )
                .bind(room)
                .bind(self.book_id)
                .bind(i16::from(span.level()))
                .bind(span.first() as i64)
                .bind(span.last() as i64)
                .fetch_one(self.pool)
                .await?,
            };
            let rebuilt = match key {
                Key::Unit(_) => Entry::new(key, &text)?,
                Key::Node(span) if span.level() == 0 => {
                    let unit = self.load_entry(Key::Unit(span.first())).await?;
                    Entry::leaf(&unit, &text)?
                }
                Key::Node(span) => {
                    let Some([left_span, right_span]) = span.children() else {
                        bail!("invalid task Orihon node span");
                    };
                    let left = self.load_entry(Key::Node(left_span)).await?;
                    let right = self.load_entry(Key::Node(right_span)).await?;
                    Entry::branch(&left, &right, &text)?
                }
            };
            if rebuilt.digest() != digest {
                bail!("task Orihon digest mismatch");
            }
            Ok(rebuilt)
        })
    }
}

impl Archive for TaskArchive<'_> {
    async fn next_seq(&self) -> Result<u64> {
        let last: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(unit_seq), -1) FROM worker_orihon_units
             WHERE room=$1 AND book_id=$2",
        )
        .bind(self.room.as_str())
        .bind(self.book_id)
        .fetch_one(self.pool)
        .await?;
        Ok(u64::try_from(i128::from(last) + 1)?)
    }

    async fn save(&self, entry: &Entry) -> Result<()> {
        let room = self.room.as_str();
        let mut tx = self.pool.begin().await?;
        sqlx::query("SELECT 1 FROM spirits WHERE room=$1 AND status='active' FOR SHARE")
            .bind(room)
            .fetch_one(&mut *tx)
            .await?;

        sqlx::query(
            "INSERT INTO worker_orihon_books(room, book_id, retained, expires_at, updated_at)
             VALUES ($1, $2, COALESCE($3, FALSE), NOW() + make_interval(days => $4), NOW())
             ON CONFLICT (room, book_id) DO UPDATE SET
               retained = COALESCE($3, worker_orihon_books.retained),
               expires_at = GREATEST(worker_orihon_books.expires_at, EXCLUDED.expires_at),
               updated_at = NOW()",
        )
        .bind(room)
        .bind(self.book_id)
        .bind(self.retain)
        .bind(i32::try_from(self.ttl_days)?)
        .execute(&mut *tx)
        .await?;

        let insert = match entry.key() {
            Key::Unit(seq) => sqlx::query(
                "INSERT INTO worker_orihon_units (room, book_id, unit_seq, body, sha256)
                 VALUES ($1, $2, $3, $4, $5) ON CONFLICT (room, book_id, unit_seq) DO NOTHING",
            )
            .bind(room)
            .bind(self.book_id)
            .bind(i64::try_from(seq)?),
            Key::Node(span) => sqlx::query(
                "INSERT INTO worker_orihon_nodes
                    (room, book_id, level, start_seq, end_seq, summary, sha256)
                 VALUES ($1, $2, $3, $4, $5, $6, $7)
                 ON CONFLICT (room, book_id, level, start_seq, end_seq) DO NOTHING",
            )
            .bind(room)
            .bind(self.book_id)
            .bind(i16::from(span.level()))
            .bind(span.first() as i64)
            .bind(span.last() as i64),
        };
        let result = insert
            .bind(entry.text())
            .bind(entry.digest())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;

        if result.rows_affected() == 0 {
            let stored = self.load_entry(entry.key()).await?;
            if stored != *entry {
                bail!("task Orihon key already holds different content");
            }
        }
        Ok(())
    }

    async fn load(&self, key: Key) -> Result<Entry> {
        self.load_entry(key).await
    }
}

/// Append a kitten turn to `(room, book_id)`. Stays in `Log` mode below `threshold` so
/// short runs incur 0 fold nodes; switches to deterministic `Fold` once `seq >= threshold`.
pub async fn record(
    pool: &PgPool,
    room: &RoomKey,
    book_id: &str,
    text: &str,
    threshold: u64,
    retain: Option<bool>,
) -> Result<Record> {
    let archive = TaskArchive::new(pool, room, book_id).with_retain(retain);
    let next = archive.next_seq().await?;
    let mode = if next >= threshold {
        OrihonMode::Fold
    } else {
        OrihonMode::Log
    };
    record_unit(&archive, mode, text, &ExtractiveCondenser).await
}

/// Build a deterministic folded view over `(room, book_id)` for epoch compaction or resume.
pub async fn view(
    pool: &PgPool,
    room: &RoomKey,
    book_id: &str,
    budget_bytes: usize,
    target_bytes: usize,
    tail_units: usize,
) -> Result<FoldView> {
    let archive = TaskArchive::new(pool, room, book_id);
    fold_view(&archive, book_id, budget_bytes, target_bytes, tail_units).await
}

/// Delete expired, non-retained ephemeral task books strictly inside `room`.
pub async fn sweep_expired(pool: &PgPool, room: &RoomKey) -> Result<u64> {
    let res = sqlx::query(
        "DELETE FROM worker_orihon_books
         WHERE room=$1 AND NOT retained AND expires_at <= NOW()",
    )
    .bind(room.as_str())
    .execute(pool)
    .await?;
    Ok(res.rows_affected())
}
