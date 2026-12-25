use super::{Entry, Key, sha256};
use crate::{Archive, Room};
use anyhow::{Result, ensure};

pub struct PgArchive<'a>(Room<'a>);

impl<'a> PgArchive<'a> {
    pub fn new(room: Room<'a>) -> Self {
        Self(room)
    }
}

impl Archive for PgArchive<'_> {
    async fn save(&self, entry: &Entry) -> Result<()> {
        let room = self.0.key.as_str();
        let digest = sha256(entry.text());
        let result = match entry.key() {
            Key::Unit(seq) => sqlx::query("INSERT INTO orihon_units (room, unit_seq, body, sha256) VALUES ($1,$2,$3,$4) ON CONFLICT (room, unit_seq) DO NOTHING")
                .bind(room).bind(i64::try_from(seq)?).bind(entry.text()).bind(&digest)
                .execute(self.0.pool).await?,
            Key::Node(span) => sqlx::query("INSERT INTO orihon_nodes (room, level, start_seq, end_seq, summary, sha256) VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT (room, level, start_seq, end_seq) DO NOTHING")
                .bind(room).bind(i16::from(span.level())).bind(span.first() as i64).bind(span.last() as i64).bind(entry.text()).bind(&digest)
                .execute(self.0.pool).await?,
        };

        // The conflicting row is immutable and a new statement sees the committed winner.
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
        let (text, digest): (String, String) = match key {
            Key::Unit(seq) => sqlx::query_as("SELECT body, sha256 FROM orihon_units WHERE room=$1 AND unit_seq=$2")
                .bind(room).bind(i64::try_from(seq)?).fetch_one(self.0.pool).await?,
            Key::Node(span) => sqlx::query_as("SELECT summary, sha256 FROM orihon_nodes WHERE room=$1 AND level=$2 AND start_seq=$3 AND end_seq=$4")
                .bind(room).bind(i16::from(span.level())).bind(span.first() as i64).bind(span.last() as i64).fetch_one(self.0.pool).await?,
        };
        Entry::verified(key, text, &digest)
    }
}
