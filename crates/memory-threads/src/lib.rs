//! Named chains of memories within one room. Membership never changes a memory.
//!
//! The Host supplies the authenticated actor. Queries use Akasha's visibility functions,
//! so `akasha::install` must run on the same database.
use akasha::Actor;
use hearth::{
    StateAtom,
    machines::{authority::RecordAuthority, spirits::SpiritLifecycle},
};
use hearth_ids::{NonEmptyText, PositiveId};
use sqlx::{PgPool, Postgres, Transaction};

mod join;
mod leave;
mod neighbors;
pub use join::{Joined, join};
pub use leave::{Left, leave};
pub use neighbors::{Direction, Neighbor, neighbors};

pub type ThreadKey = NonEmptyText<512>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("active room ownership required")]
    InactiveRoom,
    /// Never says which ID, or whether it exists: a hidden row must read like a missing one.
    #[error("a memory is unavailable in this room")]
    UnavailableMemory,
    #[error("at least one memory is required")]
    NoMemories,
    #[error("memory thread database operation failed")]
    Sql(#[from] sqlx::Error),
}

pub async fn install(pool: &PgPool) -> Result<(), Error> {
    let mut tx = pool.begin().await?;
    sqlx::raw_sql(include_str!("../sql/install.sql"))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;

    Ok(())
}

/// Hold the room and every requested memory through commit, oldest memory first.
async fn lock_memories(
    tx: &mut Transaction<'_, Postgres>,
    actor: &Actor,
    memories: &[PositiveId],
) -> Result<Vec<(i64, String)>, Error> {
    let mut ids: Vec<i64> = memories.iter().map(|id| id.get()).collect();
    ids.sort_unstable();
    ids.dedup();

    if ids.is_empty() {
        return Err(Error::NoMemories);
    }

    sqlx::query("SELECT 1 FROM spirits WHERE room=$1 AND operator_key=$2 AND status=$3 FOR SHARE")
        .bind(actor.room.as_str())
        .bind(actor.operator.as_str())
        .bind(SpiritLifecycle::Active.as_str())
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(Error::InactiveRoom)?;

    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT m.id, m.title FROM memories m
         WHERE m.id = ANY($1) AND m.room = $2 AND m.authority_state <> $4
           AND (m.operator_key IS NULL
                OR akasha_visible($3, m.operator_key, m.scope, m.min_elevation))
         ORDER BY coalesce(m.event_date, (m.created_at AT TIME ZONE 'UTC')::date), m.id
         FOR SHARE OF m",
    )
    .bind(&ids)
    .bind(actor.room.as_str())
    .bind(actor.operator.as_str())
    .bind(RecordAuthority::Archived.as_str())
    .fetch_all(&mut **tx)
    .await?;

    if rows.len() != ids.len() {
        return Err(Error::UnavailableMemory);
    }

    Ok(rows)
}
