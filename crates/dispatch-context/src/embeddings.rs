//! Optional work after a durable write. The House joins these tasks before it closes SQL.
use akasha::EmbedClient;
use chrono::Utc;
use hearth_ids::Rfc3339Timestamp;
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::{sync::Arc, time::Duration};
use tokio::{sync::Semaphore, time::timeout};
use tokio_util::task::TaskTracker;

const INLINE_GRACE: Duration = Duration::from_secs(2);
const RECEIPT_RESERVE: Duration = Duration::from_millis(500);
const MAX_WRITES: usize = 8;

/// All rooms and generations share the same provider and admission limit.
#[derive(Clone)]
pub struct Embeddings {
    client: Arc<EmbedClient>,
    pool: PgPool,
    slots: Arc<Semaphore>,
    tasks: TaskTracker,
}

impl Embeddings {
    pub fn new(pool: &PgPool, client: Arc<EmbedClient>, tasks: TaskTracker) -> Self {
        // A blocked vector must not exhaust the command pool or pin shutdown.
        // Bound the statement on PostgreSQL itself, not just the Rust future.
        let options = (*pool.connect_options())
            .clone()
            .options([("statement_timeout", "2000")]);
        let pool = PgPoolOptions::new()
            .max_connections(2)
            .acquire_timeout(Duration::from_secs(3))
            .connect_lazy_with(options);
        Self {
            client,
            pool,
            slots: Arc::new(Semaphore::new(MAX_WRITES)),
            tasks,
        }
    }

    pub fn client(&self) -> &EmbedClient {
        &self.client
    }

    /// Admit before copying the input. Never queue more bodies behind a stalled provider.
    pub async fn submit<F>(
        &self,
        kind: &'static str,
        id: i64,
        expires_at: Option<Rfc3339Timestamp>,
        start: impl FnOnce(PgPool, Arc<EmbedClient>) -> F,
    ) where
        F: Future<Output = Result<(), akasha::Error>> + Send + 'static,
    {
        let Ok(permit) = self.slots.clone().try_acquire_owned() else {
            eprintln!("{kind} {id} saved without an embedding: embedding capacity exhausted");
            return;
        };
        let job = start(self.pool.clone(), self.client.clone());
        let task = self.tasks.spawn(async move {
            let _permit = permit;
            if let Err(error) = job.await {
                eprintln!("{kind} {id} saved without an embedding: {error}");
            }
        });

        // Expiry drops only the join handle, not the tracked provider request.
        let wait = grace(expires_at);
        if !wait.is_zero()
            && let Ok(Err(error)) = timeout(wait, task).await
        {
            eprintln!("{kind} {id} embedding task failed: {error}");
        }
    }
}

fn grace(expires_at: Option<Rfc3339Timestamp>) -> Duration {
    let Some(deadline) = expires_at else {
        return INLINE_GRACE;
    };
    (deadline.as_utc() - Utc::now())
        .to_std()
        .unwrap_or_default()
        .saturating_sub(RECEIPT_RESERVE)
        .min(INLINE_GRACE)
}
