//! PostgreSQL spell registry and immutable receipts. The Host supplies authenticated scopes.

mod ledger;
mod registry;
mod types;

pub use ledger::*;
pub use registry::*;
use sqlx::PgPool;
pub use types::*;

/// Apply the spell-owned extension to an installed schema v1.
pub async fn install(pool: &PgPool) -> Result<(), Error> {
    let mut tx = pool.begin().await?;
    sqlx::raw_sql(include_str!("../sql/install.sql"))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

fn validate_git_sha(sha: &str) -> Result<(), Error> {
    if !(7..=40).contains(&sha.len())
        || !sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(Error::Invalid(
            "Git SHA must be 7–40 lowercase hexadecimal characters",
        ));
    }
    Ok(())
}
