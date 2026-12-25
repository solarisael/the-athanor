use chrono::{DateTime, Utc};
use hearth_ids::{CommonsOrRoomKey, NonEmptyText, Slug};
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use uuid::Uuid;

use crate::Insula;

const MAX_BATCH: usize = 128;

/// Host-authenticated stable session identity and the room label at observation time.
/// The label is historical, not a foreign key or authorization decision.
#[derive(Clone, Debug)]
pub struct ObservationScope {
    pub room: CommonsOrRoomKey,
    pub session_id: NonEmptyText<128>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Start,
    End,
    Point,
    Drop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Ok,
    Refused,
    Error,
    Timeout,
    Cancelled,
    Degraded,
    Unknown,
}

/// Mechanical facts only: no message bodies, arguments, or credential fields.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub event_id: Uuid,
    pub span_id: Uuid,
    pub trace_id: Uuid,
    pub parent_span_id: Option<Uuid>,
    pub operation: Slug,
    pub phase: Phase,
    pub outcome: Outcome,
    pub observed_at: DateTime<Utc>,
    pub duration_us: Option<i64>,
}

#[derive(Debug)]
pub enum IngestError {
    BatchTooLarge,
    EventConflict,
    Database(sqlx::Error),
}

impl Insula {
    /// Store at most 128 observations atomically; return the number of new events.
    /// Exact replays are accepted, but changing a stored event refuses the entire batch.
    pub async fn ingest(
        &self,
        scope: &ObservationScope,
        events: &[Observation],
    ) -> Result<u64, IngestError> {
        if events.len() > MAX_BATCH {
            return Err(IngestError::BatchTooLarge);
        }
        if events.is_empty() {
            return Ok(0);
        }

        let mut tx = self.pool.begin().await.map_err(IngestError::Database)?;
        // A new snapshot after ON CONFLICT can see the winner of a concurrent insertion.
        sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
            .execute(&mut *tx)
            .await
            .map_err(IngestError::Database)?;
        let inserted = sqlx::query(include_str!("../sql/ingest.sql"))
            .bind(self.house_id.as_str())
            .bind(scope.room.as_str())
            .bind(scope.session_id.as_str())
            .bind(Json(events))
            .execute(&mut *tx)
            .await
            .map_err(IngestError::Database)?;
        let changed: bool = sqlx::query_scalar(include_str!("../sql/replay_conflict.sql"))
            .bind(self.house_id.as_str())
            .bind(scope.session_id.as_str())
            .bind(Json(events))
            .fetch_one(&mut *tx)
            .await
            .map_err(IngestError::Database)?;

        if changed {
            tx.rollback().await.map_err(IngestError::Database)?;
            return Err(IngestError::EventConflict);
        }

        tx.commit().await.map_err(IngestError::Database)?;
        Ok(inserted.rows_affected())
    }
}
