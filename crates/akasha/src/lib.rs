//! PostgreSQL-backed room memory. Host supplies authenticated room and operator, never command fields.
use hearth_ids::{NonEmptyText, OperatorKey, RoomKey};
use sqlx::PgPool;

mod authority;
pub mod canon;
pub mod designs;
pub mod documents;
pub mod recall;
pub mod remember;
pub mod spirits;
pub use recall::EmbedClient;

pub struct Actor {
    pub room: RoomKey,
    pub operator: OperatorKey,
}

pub trait EmbeddingProvider: Sync {
    fn model(&self) -> &NonEmptyText<512>;
    fn embed(
        &self,
        input: &NonEmptyText<512>,
    ) -> impl Future<Output = Result<Vec<f32>, Error>> + Send;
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
