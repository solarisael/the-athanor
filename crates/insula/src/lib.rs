//! House-scoped telemetry. The Host supplies authenticated scope; observations never authorize work.

mod emitter;
mod observations;
mod transitions;

pub use emitter::{DrainError, DrainReport, EmitError, Emitter, Telemetry, Writer};
pub use observations::{IngestError, Observation, ObservationScope, Outcome, Phase};
pub use transitions::DailyEdge;

use hearth_ids::Slug;
use sqlx::{PgPool, Postgres, Transaction};

#[derive(Clone)]
pub struct Insula {
    pool: PgPool,
    house_id: Slug,
}

impl Insula {
    /// Bind a PostgreSQL pool to the House authenticated by the caller.
    pub fn new(pool: PgPool, house_id: Slug) -> Self {
        Self { pool, house_id }
    }

    // A replay check needs a fresh snapshot after waiting for a concurrent insert.
    // Bound server work too: cancelling a Rust future doesn't cancel a blocked SQL statement.
    async fn begin_ingest(&self) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL statement_timeout = '5s'")
            .execute(&mut *tx)
            .await?;

        Ok(tx)
    }
}

/// Install Insula's additive schema after substrate v1. Call at bootstrap, not on ingest.
pub async fn install(pool: &PgPool) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::raw_sql(include_str!("../sql/install.sql"))
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}
