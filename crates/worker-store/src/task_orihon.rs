//! Ephemeral task archives never write into the parent room's Orihon.
use anyhow::{Result, bail};
use hearth::machines::orihon::OrihonMode;
use hearth_ids::{NonEmptyText, RoomKey, Slug};
use orihon::{
    Archive, Entry, Key, ORIGIN_COLUMNS, READ_ORIGIN, READ_RECORDED_AT, StoredRow, WRITE_ORIGIN,
};
use orihon_fold::{ExtractiveCondenser, FoldView, Record, Turn, fold_view, record_unit};
use sqlx::{PgConnection, PgExecutor, PgPool, Postgres, Transaction, types::Json};
use tokio::sync::Mutex;

pub const DEFAULT_TTL_DAYS: i64 = 14;
pub const DEFAULT_FOLD_THRESHOLD: u64 = 20;

pub struct TaskArchive<'a> {
    pool: &'a PgPool,
    room: &'a RoomKey,
    book_id: &'a str,
    retain: Option<bool>,
    ttl_days: i64,
}

// Archive takes &self. Keep the book row locked through the entire fold on one
// connection, including all the condenser's reads and writes.
struct Locked<'a> {
    archive: &'a TaskArchive<'a>,
    tx: Mutex<Transaction<'static, Postgres>>,
    exists: bool,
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

    /// Keep a multi-entry read on the same generation even if its TTL elapses.
    pub async fn snapshot(&self) -> Result<impl Archive + '_> {
        self.lock(false).await
    }

    async fn lock(&self, append: bool) -> Result<Locked<'_>> {
        let mut tx = self.pool.begin().await?;
        let room = self.room.as_str();
        let exists = if append {
            sqlx::query(
                "INSERT INTO worker_orihon_books(room, book_id, retained, expires_at)
                 VALUES ($1, $2, COALESCE($3, FALSE), NOW() + make_interval(days => $4))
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
            true
        } else {
            sqlx::query("SELECT 1 FROM worker_orihon_books WHERE room=$1 AND book_id=$2 FOR UPDATE")
                .bind(room)
                .bind(self.book_id)
                .fetch_optional(&mut *tx)
                .await?
                .is_some()
        };
        sqlx::query("SELECT 1 FROM spirits WHERE room=$1 AND status='active' FOR SHARE")
            .bind(room)
            .fetch_one(&mut *tx)
            .await?;
        Ok(Locked {
            archive: self,
            tx: Mutex::new(tx),
            exists,
        })
    }

    async fn end(&self, db: impl PgExecutor<'_>) -> Result<u64> {
        let last: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(unit_seq), -1) FROM worker_orihon_units
             WHERE room=$1 AND book_id=$2",
        )
        .bind(self.room.as_str())
        .bind(self.book_id)
        .fetch_one(db)
        .await?;
        Ok(u64::try_from(i128::from(last) + 1)?)
    }

    async fn fetch(&self, db: impl PgExecutor<'_>, key: Key) -> Result<Entry> {
        let room = self.room.as_str();
        let unit = format!(
            "SELECT body, NULL::text, sha256, {READ_RECORDED_AT}, {READ_ORIGIN}
             FROM worker_orihon_units WHERE room=$1 AND book_id=$2 AND unit_seq=$3"
        );
        let select = match key {
            Key::Unit(seq) => sqlx::query_as(&unit)
                .bind(room)
                .bind(self.book_id)
                .bind(i64::try_from(seq)?),
            Key::Node(span) => sqlx::query_as(
                "SELECT summary, worker_orihon_source(room,book_id,level,start_seq,end_seq), sha256,
                    created_at, NULL::jsonb
                 FROM worker_orihon_nodes
                 WHERE room=$1 AND book_id=$2 AND level=$3 AND start_seq=$4 AND end_seq=$5",
            )
            .bind(room)
            .bind(self.book_id)
            .bind(i16::from(span.level()))
            .bind(span.first() as i64)
            .bind(span.last() as i64),
        };
        let (text, source, digest, at, origin): StoredRow = select.fetch_one(db).await?;
        Ok(Entry::verified(key, text, source, digest)?
            .said_by(origin.map(|origin| origin.0))
            .recorded(at))
    }

    async fn find(
        &self,
        db: impl PgExecutor<'_>,
        harness: &Slug,
        turn: &NonEmptyText<256>,
    ) -> Result<Option<u64>> {
        let seq: Option<i64> = sqlx::query_scalar(
            "SELECT unit_seq FROM worker_orihon_units
             WHERE room=$1 AND book_id=$2 AND harness=$3 AND source_turn_id=$4",
        )
        .bind(self.room.as_str())
        .bind(self.book_id)
        .bind(harness.as_str())
        .bind(turn.as_str())
        .fetch_optional(db)
        .await?;
        Ok(seq.map(u64::try_from).transpose()?)
    }

    async fn insert(&self, db: &mut PgConnection, entry: &Entry) -> Result<()> {
        let room = self.room.as_str();
        let unit = format!(
            "INSERT INTO worker_orihon_units
                (room, book_id, unit_seq, body, sha256, {ORIGIN_COLUMNS})
             SELECT $1, $2, $3, $5, $6, {WRITE_ORIGIN} FROM (SELECT $4::jsonb AS doc) origin
             ON CONFLICT DO NOTHING"
        );
        let insert = match entry.key() {
            Key::Unit(seq) => sqlx::query(&unit)
                .bind(room)
                .bind(self.book_id)
                .bind(i64::try_from(seq)?)
                .bind(entry.origin().map(Json)),
            Key::Node(span) => sqlx::query(
                "INSERT INTO worker_orihon_nodes
                    (room, book_id, level, start_seq, end_seq, summary, sha256)
                 VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT DO NOTHING",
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
            .execute(&mut *db)
            .await?;
        if result.rows_affected() == 0 && self.fetch(db, entry.key()).await? != *entry {
            bail!("task Orihon key already holds different content");
        }
        Ok(())
    }
}

impl Archive for TaskArchive<'_> {
    async fn next_seq(&self) -> Result<u64> {
        self.end(self.pool).await
    }

    async fn save(&self, entry: &Entry) -> Result<()> {
        let book = self.lock(true).await?;
        book.save(entry).await?;
        book.tx.into_inner().commit().await?;
        Ok(())
    }

    async fn load(&self, key: Key) -> Result<Entry> {
        self.fetch(self.pool, key).await
    }

    async fn find_turn(&self, harness: &Slug, turn: &NonEmptyText<256>) -> Result<Option<u64>> {
        self.find(self.pool, harness, turn).await
    }
}

impl Archive for Locked<'_> {
    async fn next_seq(&self) -> Result<u64> {
        if !self.exists {
            return Ok(0);
        }
        self.archive.end(&mut **self.tx.lock().await).await
    }

    async fn save(&self, entry: &Entry) -> Result<()> {
        self.archive.insert(&mut *self.tx.lock().await, entry).await
    }

    async fn load(&self, key: Key) -> Result<Entry> {
        if !self.exists {
            return Err(sqlx::Error::RowNotFound.into());
        }
        self.archive.fetch(&mut **self.tx.lock().await, key).await
    }

    async fn find_turn(&self, harness: &Slug, turn: &NonEmptyText<256>) -> Result<Option<u64>> {
        let mut tx = self.tx.lock().await;
        self.archive.find(&mut **tx, harness, turn).await
    }
}

/// Assign the sequence only after the book upsert has serialized competing writers.
pub async fn record(
    pool: &PgPool,
    room: &RoomKey,
    book_id: &str,
    turn: Turn<'_>,
    threshold: u64,
    retain: Option<bool>,
) -> Result<Record> {
    let archive = TaskArchive::new(pool, room, book_id).with_retain(retain);
    let book = archive.lock(true).await?;
    let mode = if book.next_seq().await? >= threshold {
        OrihonMode::Fold
    } else {
        OrihonMode::Log
    };
    let receipt = record_unit(&book, mode, turn, &ExtractiveCondenser).await?;
    book.tx.into_inner().commit().await?;
    Ok(receipt)
}

/// Building missing nodes must not renew an expired book or create an empty one.
pub async fn view(
    pool: &PgPool,
    room: &RoomKey,
    book_id: &str,
    budget_bytes: usize,
    target_bytes: usize,
    tail_units: usize,
) -> Result<FoldView> {
    let archive = TaskArchive::new(pool, room, book_id);
    let book = archive.lock(false).await?;
    let view = fold_view(&book, book_id, budget_bytes, target_bytes, tail_units).await?;
    book.tx.into_inner().commit().await?;
    Ok(view)
}

/// Leave busy books for a later pass rather than waiting behind a writer or fold.
pub async fn sweep_expired(pool: &PgPool, room: &RoomKey) -> Result<u64> {
    let res = sqlx::query(
        "DELETE FROM worker_orihon_books
         WHERE room=$1 AND book_id IN (
            SELECT book_id FROM worker_orihon_books
            WHERE room=$1 AND NOT retained AND expires_at <= NOW()
            FOR UPDATE SKIP LOCKED
         )",
    )
    .bind(room.as_str())
    .execute(pool)
    .await?;
    Ok(res.rows_affected())
}
