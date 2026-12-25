//! Optional embeddings. A stopped provider costs meaning-based recall, never the command.
use std::sync::Arc;

use akasha::{Actor, EmbedClient, Error, recall};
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

    pub(crate) async fn search(&self, actor: &Actor, request: &RecallQuery) -> F<recall::Recall> {
        let profile = recall::RankingProfile::Flat;

        if let Some(client) = self.embed_client.as_deref() {
            let minimum = UnitFraction::parse(MINIMUM_SIMILARITY).map_err(failure_map::storage)?;
            let found =
                recall::search_semantic(&self.pool, actor, request, profile, client, minimum).await;

            match found {
                // Both describe the provider's reply. A database failure must stay visible.
                Err(error @ (Error::Embed(_) | Error::Refused(_))) => {
                    eprintln!("Semantic recall unavailable, using lexical recall: {error}");
                }
                settled => return settled.map_err(failure_map::akasha),
            }
        }

        recall::search(&self.pool, actor, request, profile)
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
