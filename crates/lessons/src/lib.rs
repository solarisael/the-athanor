//! Scoped lesson storage and local source matching.

pub mod firing;
pub mod store;
pub use lesson_triggers as triggers;

#[derive(Debug)]
pub enum Error {
    /// Refused before any SQL ran. The reason is safe to show the caller.
    InvalidInput(&'static str),
    /// A matched lesson was edited or removed before its fire was recorded.
    Changed,
    Storage(sqlx::Error),
}

impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        Self::Storage(error)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidInput(reason) => reason,
            Self::Changed => "matched lesson changed during evaluation",
            Self::Storage(_) => "lesson storage operation failed",
        })
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Storage(error) => Some(error),
            _ => None,
        }
    }
}

/// Install the firing ledger after schema v1.
pub async fn install(pool: &sqlx::PgPool) -> Result<(), sqlx::Error> {
    sqlx::raw_sql(include_str!("../sql/install.sql"))
        .execute(pool)
        .await?;
    Ok(())
}
