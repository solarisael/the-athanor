//! PostgreSQL owns handoffs. JetStream carries only signed pointers.
use hearth_ids::RoomKey;
use sqlx::PgPool;

pub mod boats;
pub mod cranes;
pub mod hallways;
pub mod orihon;
pub mod sea;

/// The Host supplies the authenticated room independently of commands.
pub struct Room<'a> {
    pub pool: &'a PgPool,
    pub key: &'a RoomKey,
}

pub trait Archive {
    fn save(&self, entry: &orihon::Entry) -> impl Future<Output = anyhow::Result<()>> + Send;
    fn load(&self, key: orihon::Key) -> impl Future<Output = anyhow::Result<orihon::Entry>> + Send;
}

pub async fn install(pool: &PgPool) -> sqlx::Result<()> {
    sqlx::raw_sql(include_str!("../sql/install.sql"))
        .execute(pool)
        .await?;
    Ok(())
}
