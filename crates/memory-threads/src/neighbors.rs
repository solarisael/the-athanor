use crate::Error;
use akasha::Actor;
use hearth_ids::PositiveId;
use serde::Serialize;
use sqlx::PgPool;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum Direction {
    Previous,
    Next,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Neighbor {
    /// The recalled memory this neighbor belongs beside.
    pub memory_id: i64,
    pub thread: String,
    pub direction: Direction,
    pub neighbor_id: i64,
    pub title: String,
    pub excerpt: String,
    /// A superseded or archived neighbor is still history; the reader must see that it is.
    pub authority_state: String,
    pub superseded_by: Option<i64>,
}

/// Directly linked members around recalled memories, at most six for each.
/// Memories that Recall could not return itself contribute nothing.
pub async fn neighbors(
    pool: &PgPool,
    actor: &Actor,
    memories: &[PositiveId],
) -> Result<Vec<Neighbor>, Error> {
    if memories.is_empty() {
        return Ok(Vec::new());
    }

    let ids: Vec<i64> = memories.iter().map(|id| id.get()).collect();

    Ok(sqlx::query_as(include_str!("neighbors.sql"))
        .bind(actor.room.as_str())
        .bind(actor.operator.as_str())
        .bind(ids)
        .fetch_all(pool)
        .await?)
}
