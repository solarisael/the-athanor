//! The Anamnesis Cabinet: counsel drawn from lived repetitions. Counsel is never canon.
#![forbid(unsafe_code)]

mod read;
mod write;

pub use read::{Drawer, Rep, Shelf, read};
pub use write::{Notes, Receipt, write};

use akasha::Actor;
use sqlx::{PgConnection, PgPool};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Anamnesis database operation failed")]
    Sql(#[from] sqlx::Error),
    #[error("the Cabinet needs an active room and its operator")]
    Inactive,
    #[error("no cycle has that title")]
    NoCycle,
    #[error("{0}")]
    Refused(&'static str),
}

/// Install the Cabinet after schema v1. Safe to repeat.
pub async fn install(pool: &PgPool) -> Result<(), Error> {
    sqlx::raw_sql(include_str!("../sql/install.sql"))
        .execute(pool)
        .await?;
    Ok(())
}

/// Hold the actor's room against retirement until the caller's transaction ends.
async fn fence(db: &mut PgConnection, actor: &Actor) -> Result<(), Error> {
    sqlx::query(
        "SELECT 1 FROM spirits
         WHERE room = $1 AND operator_key = $2 AND status = 'active' FOR SHARE",
    )
    .bind(actor.room.as_str())
    .bind(actor.operator.as_str())
    .fetch_optional(db)
    .await?
    .ok_or(Error::Inactive)?;

    Ok(())
}
