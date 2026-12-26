use anyhow::Result;

use super::{Entry, Key};
use crate::Archive;
use chrono::{DateTime, Utc};
use hearth_ids::{NonEmptyText, RoomKey, Slug, TurnOrigin};
use sqlx::{PgPool, types::Json};

/// Room and task pages keep an origin in the same columns.
pub const ORIGIN_COLUMNS: &str = "harness, harness_session_id, source_turn_id, model, said_at";
/// Legacy dates can exceed even Chrono's range. Keep the stored value but omit it on read.
pub const READ_RECORDED_AT: &str = "CASE WHEN created_at >= '0001-01-01 00:00:00Z'::timestamptz
    AND created_at < '10000-01-01 00:00:00Z'::timestamptz THEN created_at END";
/// Those columns as one JSON object, or NULL when the page has no origin.
pub const READ_ORIGIN: &str = "CASE WHEN harness IS NOT NULL THEN jsonb_strip_nulls(
    jsonb_build_object('harness', harness, 'harness_session_id', harness_session_id,
        'source_turn_id', source_turn_id, 'model', model, 'said_at',
        to_char(said_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'))) END";
/// The reverse, from one JSON object in a column named `doc`.
pub const WRITE_ORIGIN: &str = "doc->>'harness', doc->>'harness_session_id',
    doc->>'source_turn_id', doc->>'model', (doc->>'said_at')::timestamptz";

/// Text, source digest, own digest, storage time and origin.
pub type StoredRow = (
    String,
    Option<String>,
    String,
    Option<DateTime<Utc>>,
    Option<Json<TurnOrigin>>,
);

/// Requires `orihon::install` after the base schema. Its insert triggers verify
/// the digest against the immutable predecessor or exact child pair in this room.
pub struct PgArchive<'a> {
    pool: &'a PgPool,
    key: &'a RoomKey,
}

impl<'a> PgArchive<'a> {
    pub fn new(pool: &'a PgPool, key: &'a RoomKey) -> Self {
        Self { pool, key }
    }
}

impl Archive for PgArchive<'_> {
    async fn next_seq(&self) -> Result<u64> {
        let last: i64 =
            sqlx::query_scalar("SELECT COALESCE(MAX(unit_seq),-1) FROM orihon_units WHERE room=$1")
                .bind(self.key.as_str())
                .fetch_one(self.pool)
                .await?;
        Ok(u64::try_from(i128::from(last) + 1)?)
    }
    async fn save(&self, entry: &Entry) -> Result<()> {
        let room = self.key.as_str();
        let mut tx = self.pool.begin().await?;
        sqlx::query("SELECT 1 FROM spirits WHERE room=$1 AND status='active' FOR SHARE")
            .bind(room)
            .fetch_one(&mut *tx)
            .await?;

        let unit = format!(
            "INSERT INTO orihon_units (room, unit_seq, body, sha256, {ORIGIN_COLUMNS})
             SELECT $1,$2,$4,$5,{WRITE_ORIGIN} FROM (SELECT $3::jsonb AS doc) origin
             ON CONFLICT (room, unit_seq) DO NOTHING"
        );
        let insert = match entry.key() {
            Key::Unit(seq) => sqlx::query(&unit)
                .bind(room)
                .bind(i64::try_from(seq)?)
                .bind(entry.origin().map(Json)),
            Key::Node(span) => sqlx::query(
                "INSERT INTO orihon_nodes (room, level, start_seq, end_seq, summary, sha256)
                 VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT (room, level, start_seq, end_seq) DO NOTHING",
            )
            .bind(room)
            .bind(i16::from(span.level()))
            .bind(span.first() as i64)
            .bind(span.last() as i64),
        };
        let result = insert
            .bind(entry.text())
            .bind(&entry.digest)
            .execute(&mut *tx)
            .await?;

        tx.commit().await?;

        // After a conflict a new statement sees the committed winner.
        if result.rows_affected() == 0 {
            entry.check_retry(&self.load(entry.key()).await?)?;
        }

        Ok(())
    }

    async fn load(&self, key: Key) -> Result<Entry> {
        let room = self.key.as_str();
        let unit = format!(
            "SELECT body, NULL::text, sha256, {READ_RECORDED_AT}, {READ_ORIGIN}
             FROM orihon_units WHERE room=$1 AND unit_seq=$2"
        );
        let select = match key {
            Key::Unit(seq) => sqlx::query_as(&unit).bind(room).bind(i64::try_from(seq)?),
            Key::Node(span) => sqlx::query_as(
                "SELECT summary, orihon_source(room,level,start_seq,end_seq), sha256, created_at, NULL::jsonb
                 FROM orihon_nodes WHERE room=$1 AND level=$2 AND start_seq=$3 AND end_seq=$4",
            )
            .bind(room)
            .bind(i16::from(span.level()))
            .bind(span.first() as i64)
            .bind(span.last() as i64),
        };
        let (text, source, digest, at, origin): StoredRow = select.fetch_one(self.pool).await?;

        Ok(Entry::verified(key, text, source, digest)?
            .said_by(origin.map(|origin| origin.0))
            .recorded(at))
    }

    async fn find_turn(&self, harness: &Slug, turn: &NonEmptyText<256>) -> Result<Option<u64>> {
        let seq: Option<i64> = sqlx::query_scalar(
            "SELECT unit_seq FROM orihon_units WHERE room=$1 AND harness=$2 AND source_turn_id=$3",
        )
        .bind(self.key.as_str())
        .bind(harness.as_str())
        .bind(turn.as_str())
        .fetch_optional(self.pool)
        .await?;

        Ok(seq.map(u64::try_from).transpose()?)
    }
}
