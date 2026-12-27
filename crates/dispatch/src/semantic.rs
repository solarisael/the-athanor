//! Optional embeddings. A stopped provider costs meaning-based recall, never the command.
use std::sync::Arc;

use akasha::{Actor, EmbedClient, recall};
use dispatch_context::Embeddings;
use hearth_ids::{NonEmptyText, Rfc3339Timestamp, UnitFraction};
use jev_client::JevClient;
use protocol::commands::memory::RecallQuery;

use crate::{F, PgHouse, failure_map};

const MINIMUM_SIMILARITY: f64 = 0.35;

impl PgHouse {
    pub fn with_embeddings(mut self, embeddings: Embeddings) -> Self {
        self.embeddings = Some(embeddings);
        self
    }

    pub(crate) fn embed_client(&self) -> Option<&EmbedClient> {
        self.embeddings.as_ref().map(Embeddings::client)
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

    pub(crate) async fn embed_memory(
        &self,
        id: i64,
        body: &NonEmptyText<65_536>,
        expires_at: Option<Rfc3339Timestamp>,
    ) {
        if let Some(embeddings) = &self.embeddings {
            embeddings
                .submit("Memory", id, expires_at, |pool, client| {
                    let body = body.clone();
                    async move { client.passage(body).await?.upsert(&pool, id).await }
                })
                .await;
        }
    }
}
