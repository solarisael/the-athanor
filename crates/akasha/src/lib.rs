//! PostgreSQL-backed room memory. Host supplies authenticated room and operator, never command fields.
use hearth_ids::{OperatorKey, RoomKey};
use sqlx::PgPool;

pub mod backup;
pub mod canon;
pub mod documents;
pub mod recall;
pub mod remember;
pub mod spirits;
pub mod state;
pub use recall::EmbedClient;

pub struct Actor {
    pub room: RoomKey,
    pub operator: OperatorKey,
}

pub trait EmbeddingProvider: Sync {
    fn model(&self) -> &str;
    fn embed(&self, input: String) -> impl Future<Output = Result<Vec<f32>, Error>> + Send;
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Akasha database operation failed")]
    Sql(#[from] sqlx::Error),
    #[error("{0}")]
    Refused(&'static str),
    #[error("embedding request failed")]
    Embed(#[from] reqwest::Error),
}

pub async fn install(pool: &PgPool) -> Result<(), Error> {
    sqlx::raw_sql(include_str!("../sql/install.sql"))
        .execute(pool)
        .await?;
    Ok(())
}
