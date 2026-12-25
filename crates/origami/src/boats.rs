use crate::{Room, sea::payload_digest};
use anyhow::{Result, ensure};
use hearth_ids::OperatorKey;
use sha2::{Digest, Sha256};

pub const MEMORY_KIND: &str = "paper-boat";
pub const EVENT_KIND: &str = "boat.ready";
pub const PAPER_BOAT_MAX_BODY_BYTES: usize = 64 * 1024;
pub const PAPER_BOAT_MAX_UNBOATED: i64 = 64;

#[derive(sqlx::FromRow, Debug)]
pub struct Boat {
    pub id: i64,
    pub outbox_id: i64,
    pub source_path: String,
    pub body: String,
    pub operator_key: Option<String>,
    pub digest: String,
}

#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct Receipt {
    pub memory_id: i64,
    pub outbox_id: i64,
    pub source_path: String,
}

pub fn source_identity(room: &str, author: Option<&str>, body: &str) -> String {
    let mut hash = Sha256::new();
    if let Some(author) = author {
        hash.update(b"operator-authored-paper-boat\0");
        for part in [room, author, body] {
            hash.update((part.len() as u64).to_be_bytes());
            hash.update(part);
        }
    } else {
        hash.update(MEMORY_KIND);
        hash.update([0]);
        hash.update(room);
        hash.update([0]);
        hash.update(body);
    }
    format!("db-only/paper-boats/sha256-{:x}.md", hash.finalize())
}

impl Room<'_> {
    /// Serialize before allocating ids so concurrent casts cannot invert wake order.
    pub async fn sleep(&self, body: &str, operator: Option<&OperatorKey>) -> Result<Receipt> {
        ensure!(!body.trim().is_empty(), "empty boat");
        ensure!(body.len() <= PAPER_BOAT_MAX_BODY_BYTES, "oversize boat");
        let room = self.key.as_str();
        let author = operator.map(OperatorKey::as_str);
        let path = source_identity(room, author, body);
        let mut tx = self.pool.begin().await?;
        sqlx::query("SELECT room FROM spirits WHERE room=$1 AND status='active' AND ($2::text IS NULL OR operator_key=$2) FOR UPDATE")
            .bind(room).bind(author).fetch_one(&mut *tx).await?;
        let existing=sqlx::query_as("SELECT id AS memory_id,outbox_id,source_path FROM active_boats WHERE room=$1 AND source_path=$2 AND body=$3")
            .bind(room).bind(&path).bind(body).fetch_optional(&mut *tx).await?;

        if let Some(receipt) = existing {
            tx.commit().await?;
            return Ok(receipt);
        }

        let receipt = sqlx::query_as(
            "WITH boat AS (
            INSERT INTO memories(room,operator_key,kind,title,body,event_date)
            VALUES($1,$2,$3,'paper boat — ' || CURRENT_DATE,$4,CURRENT_DATE) RETURNING id
        ), crane AS (
            INSERT INTO crane_outbox(room,lane,record_id,digest)
            SELECT $1,$5,id,$6 FROM boat RETURNING record_id,outbox_id
        ) INSERT INTO paper_boats(memory_id,outbox_id,source_path)
          SELECT record_id,outbox_id,$7 FROM crane RETURNING memory_id,outbox_id,source_path",
        )
        .bind(room)
        .bind(author)
        .bind(MEMORY_KIND)
        .bind(body)
        .bind(EVENT_KIND)
        .bind(payload_digest(body.as_bytes()))
        .bind(path)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(receipt)
    }

    pub async fn wake(&self) -> Result<Boat> {
        let boat: Boat =
            sqlx::query_as("SELECT * FROM active_boats WHERE room=$1 ORDER BY id DESC LIMIT 1")
                .bind(self.key.as_str())
                .fetch_one(self.pool)
                .await?;
        ensure!(
            boat.digest == payload_digest(boat.body.as_bytes()),
            "boat digest mismatch"
        );
        ensure!(
            boat.source_path
                == source_identity(self.key.as_str(), boat.operator_key.as_deref(), &boat.body),
            "boat identity mismatch"
        );
        Ok(boat)
    }

    pub async fn unboated_tail(&self) -> Result<Vec<(i64, String)>> {
        Ok(sqlx::query_as("SELECT id,title FROM memories WHERE room=$1 AND authority_state='active' AND kind<>$2
           AND id>coalesce((SELECT max(id) FROM active_boats WHERE room=$1),0) ORDER BY id DESC LIMIT $3")
            .bind(self.key.as_str()).bind(MEMORY_KIND).bind(PAPER_BOAT_MAX_UNBOATED).fetch_all(self.pool).await?)
    }
}
