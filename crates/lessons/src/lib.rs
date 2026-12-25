//! Scoped lesson storage and local source matching.

pub mod firing;
pub mod store;
pub mod triggers;

/// Install the firing ledger after schema v1.
pub async fn install(pool: &sqlx::PgPool) -> Result<(), sqlx::Error> {
    sqlx::raw_sql(include_str!("../sql/install.sql"))
        .execute(pool)
        .await?;
    Ok(())
}
