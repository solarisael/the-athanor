use anyhow::{Result, ensure};

use super::{Entry, Key};
use crate::{Archive, Room};

/// Requires `origami::install` after the base schema. Its insert triggers verify
/// the digest against the immutable predecessor or exact child pair in this room.
pub struct PgArchive<'a>(Room<'a>);

impl<'a> PgArchive<'a> {
    pub fn new(room: Room<'a>) -> Self {
        Self(room)
    }
}

impl Archive for PgArchive<'_> {
    async fn save(&self, entry: &Entry) -> Result<()> {
        let room = self.0.key.as_str();
        let insert = match entry.key() {
            Key::Unit(seq) => sqlx::query(
                "INSERT INTO orihon_units (room, unit_seq, body, sha256)
                 VALUES ($1,$2,$3,$4) ON CONFLICT (room, unit_seq) DO NOTHING",
            )
            .bind(room)
            .bind(i64::try_from(seq)?),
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
            .execute(self.0.pool)
            .await?;

        // After a conflict a new statement sees the committed winner.
        if result.rows_affected() == 0 {
            ensure!(
                self.load(entry.key()).await? == *entry,
                "Orihon key already holds different content"
            );
        }

        Ok(())
    }

    async fn load(&self, key: Key) -> Result<Entry> {
        let room = self.0.key.as_str();
        let select = match key {
            Key::Unit(seq) => sqlx::query_as(
                "SELECT body, NULL::text, sha256 FROM orihon_units
                 WHERE room=$1 AND unit_seq=$2",
            )
            .bind(room)
            .bind(i64::try_from(seq)?),
            Key::Node(span) => sqlx::query_as(
                "SELECT summary, orihon_source(room,level,start_seq,end_seq), sha256
                 FROM orihon_nodes WHERE room=$1 AND level=$2 AND start_seq=$3 AND end_seq=$4",
            )
            .bind(room)
            .bind(i16::from(span.level()))
            .bind(span.first() as i64)
            .bind(span.last() as i64),
        };
        let (text, source, digest) = select.fetch_one(self.0.pool).await?;

        Entry::verified(key, text, source, digest)
    }
}
