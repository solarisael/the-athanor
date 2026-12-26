use crate::{Room, sea::payload_digest};
use anyhow::{Result, bail};
use chrono::{DateTime, NaiveDate, Utc};
use hearth_ids::{OperatorKey, PositiveId, RoomKey, Sha256Hex};
use sha2::{Digest, Sha256};

pub const MEMORY_KIND: &str = "paper-boat";
pub const EVENT_KIND: &str = "boat.ready";
pub const PAPER_BOAT_MAX_BODY_BYTES: usize = 64 * 1024;
pub const PAPER_BOAT_MAX_UNBOATED: i64 = 64;

#[derive(sqlx::FromRow, Debug)]
pub struct Boat {
    #[sqlx(try_from = "i64")]
    pub id: PositiveId,
    #[sqlx(try_from = "i64")]
    pub outbox_id: PositiveId,
    #[sqlx(try_from = "String")]
    pub room: RoomKey,
    pub title: String,
    pub event_date: Option<NaiveDate>,
    #[sqlx(rename = "memory_created_at")]
    pub created_at: DateTime<Utc>,
    pub source_path: String,
    pub body: String,
    pub operator_key: Option<String>,
    #[sqlx(try_from = "String")]
    pub digest: Sha256Hex,
}

impl Boat {
    pub(crate) fn verify(&self) -> Result<()> {
        if self.body.len() > PAPER_BOAT_MAX_BODY_BYTES {
            bail!("oversize boat");
        }
        if self.digest.as_str() != payload_digest(self.body.as_bytes()) {
            bail!("boat digest mismatch");
        }
        if self.source_path
            != source_identity(self.room.as_str(), self.operator_key.as_deref(), &self.body)
        {
            bail!("boat identity mismatch");
        }
        Ok(())
    }
}

#[derive(sqlx::FromRow, Debug)]
pub struct UnboatedMemory {
    #[sqlx(try_from = "i64")]
    pub id: PositiveId,
    pub title: String,
    pub event_date: Option<NaiveDate>,
    pub created_at: DateTime<Utc>,
}

pub struct Tail {
    pub records: Vec<UnboatedMemory>,
    pub truncated: bool,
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
        if body.len() > PAPER_BOAT_MAX_BODY_BYTES {
            bail!("oversize boat");
        }
        if body.trim().is_empty() {
            bail!("empty boat");
        }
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
            INSERT INTO memories(room,operator_key,scope,kind,title,body,event_date)
            VALUES($1,$2,'private',$3,'paper boat — ' || CURRENT_DATE,$4,CURRENT_DATE) RETURNING id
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

    /// The latest boat this operator may read. A reassigned room keeps its former
    /// operator's private letters, so the room key alone never opens one. Imported
    /// boats are company-scoped and open to whoever holds the room.
    pub async fn wake(&self, operator: &OperatorKey) -> Result<Option<Boat>> {
        // Bound the transfer without skipping a damaged latest boat for an older one.
        let boat = sqlx::query_as::<_, Boat>(
            "SELECT room,id,outbox_id,title,event_date,memory_created_at,
            operator_key,digest,source_path,left(body,$2) AS body FROM active_boats
            WHERE room=$1 AND (operator_key IS NULL OR scope='company' OR operator_key=$3)
            ORDER BY id DESC LIMIT 1",
        )
        .bind(self.key.as_str())
        .bind(PAPER_BOAT_MAX_BODY_BYTES as i32 + 1)
        .bind(operator.as_str())
        .fetch_optional(self.pool)
        .await?;

        if let Some(value) = &boat {
            value.verify()?;
        }
        Ok(boat)
    }

    /// When the boat that `wake` returns was written.
    pub async fn boated_at(&self, operator: &OperatorKey) -> Result<Option<DateTime<Utc>>> {
        Ok(sqlx::query_scalar(
            "SELECT memory_created_at FROM active_boats
             WHERE room=$1 AND (operator_key IS NULL OR scope='company' OR operator_key=$2)
             ORDER BY id DESC LIMIT 1",
        )
        .bind(self.key.as_str())
        .bind(operator.as_str())
        .fetch_optional(self.pool)
        .await?)
    }

    /// This room's memories the operator may recall that are newer than the boat `wake`
    /// returns. Recall also reaches the House commons; a room's tail does not.
    /// Needs Akasha's `akasha_recallable` in the database; installing Origami does not.
    pub async fn unboated_tail(&self, operator: &OperatorKey) -> Result<Tail> {
        // The cutoff must match wake's filter: a boat this operator cannot read hides nothing.
        let mut records = sqlx::query_as(
            "SELECT id,title,event_date,created_at FROM akasha_recallable($1,$2)
            WHERE room=$1 AND id>coalesce((SELECT max(id) FROM active_boats
                WHERE room=$1 AND (operator_key IS NULL OR scope='company' OR operator_key=$2)),0)
            ORDER BY id DESC LIMIT $3",
        )
        .bind(self.key.as_str())
        .bind(operator.as_str())
        .bind(PAPER_BOAT_MAX_UNBOATED + 1)
        .fetch_all(self.pool)
        .await?;
        let truncated = records.len() > PAPER_BOAT_MAX_UNBOATED as usize;
        records.truncate(PAPER_BOAT_MAX_UNBOATED as usize);
        Ok(Tail { records, truncated })
    }
}
