//! Optional embeddings. A stopped provider costs meaning-based recall, never the command.
use std::sync::Arc;

use akasha::{Actor, EmbedClient, recall};
use jev_client::JevClient;
use hearth_ids::{NonEmptyText, UnitFraction};
use protocol::commands::memory::RecallQuery;

use crate::{F, PgHouse, failure_map};

const MINIMUM_SIMILARITY: f64 = 0.35;

impl PgHouse {
    /// Share one connection pool across rooms. Without it, recall stays lexical.
    pub fn with_embed_client(mut self, client: Arc<EmbedClient>) -> Self {
        self.embed_client = Some(client);
        self
    }

    /// Share one optional TypeSafe/Jev client across rooms. Without it, turns stay local.
    pub fn with_jev_client(mut self, client: Option<Arc<JevClient>>) -> Self {
        self.jev_client = client;
        self
    }

    pub(crate) async fn search(
        &self,
        actor: &Actor,
        request: &RecallQuery,
        vector: Option<&recall::QueryVector<'_>>,
    ) -> F<recall::Recall> {
        let minimum = UnitFraction::parse(MINIMUM_SIMILARITY).map_err(failure_map::storage)?;
        recall::search_prepared(
            &self.pool,
            actor,
            request,
            recall::RankingProfile::Flat,
            vector.map(|v| (v, minimum)),
        )
        .await
        .map_err(failure_map::akasha)
    }

    /// Call after commit. The memory is already durable, so a failure here must not
    /// reach the caller: a retried `remember` would store it twice.
    pub(crate) async fn embed_memory(&self, id: i64, body: &NonEmptyText<65_536>) {
        let Some(client) = self.embed_client.as_deref() else {
            return;
        };
        let stored = async {
            let passage = client.passage(body.clone()).await?;
            passage.upsert(&self.pool, id).await
        };

        if let Err(error) = stored.await {
            eprintln!("Memory {id} saved without an embedding: {error}");
        }
    }
}
