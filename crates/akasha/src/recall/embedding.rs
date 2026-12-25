use std::{num::NonZeroUsize, time::Duration};

use reqwest::{Client, Url, redirect::Policy};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

use crate::{EmbeddingProvider, Error};
use hearth_ids::NonEmptyText;

/// Passage evidence bound to the exact body sent to the configured model.
pub struct Embedding {
    pub(crate) model: NonEmptyText<512>,
    pub(crate) values: Vec<f32>,
    pub(crate) input: NonEmptyText<65_536>,
}

impl Embedding {
    /// Replace the stored vector, including one from another model. Refuses a memory
    /// whose body is not the exact text that was embedded.
    pub async fn upsert(&self, pool: &PgPool, memory_id: i64) -> Result<(), Error> {
        sqlx::query(
            "INSERT INTO akasha_embeddings(memory_id,model,embedding)
            SELECT id,$2,$3 FROM memories WHERE id=$1 AND body=$4
            ON CONFLICT (memory_id) DO UPDATE SET model=EXCLUDED.model,embedding=EXCLUDED.embedding
            RETURNING memory_id",
        )
        .bind(memory_id)
        .bind(self.model.as_str())
        .bind(&self.values)
        .bind(self.input.as_str())
        .fetch_one(pool)
        .await?;
        Ok(())
    }
}

/// A reusable Ollama embedding connection pool. The endpoint is Host configuration.
pub struct EmbedClient {
    http: Client,
    endpoint: Url,
    model: NonEmptyText<512>,
    dimensions: NonZeroUsize,
}

impl EmbedClient {
    /// Configure a full `/api/embed` URL. No network call is made here.
    pub fn new(
        endpoint: Url,
        model: NonEmptyText<512>,
        dimensions: NonZeroUsize,
        timeout: Duration,
    ) -> Result<Self, Error> {
        if timeout.is_zero() {
            return Err(Error::Refused("embedding timeout must be nonzero"));
        }

        // A redirected POST must not send memory content to a different authority.
        let http = Client::builder()
            .timeout(timeout)
            .redirect(Policy::none())
            .no_proxy()
            .build()?;
        Ok(Self {
            http,
            endpoint,
            model,
            dimensions,
        })
    }

    /// Embed stored content using the same model and dimensions as query embedding.
    pub async fn passage(&self, body: NonEmptyText<65_536>) -> Result<Embedding, Error> {
        let values = self.fetch_embedding("passage", body.as_str()).await?;
        Ok(Embedding {
            model: self.model.clone(),
            values,
            input: body,
        })
    }

    async fn fetch_embedding(&self, role: &str, text: &str) -> Result<Vec<f32>, Error> {
        let response = self
            .http
            .post(self.endpoint.clone())
            .json(&EmbedRequest {
                model: self.model.as_str(),
                input: format!("{role}: {text}"),
            })
            .send()
            .await
            .map_err(reqwest::Error::without_url)?
            .error_for_status()
            .map_err(reqwest::Error::without_url)?;

        if !response.status().is_success() {
            return Err(Error::Refused("embedding endpoint did not return success"));
        }

        let EmbedResponse { model, embeddings } =
            response.json().await.map_err(reqwest::Error::without_url)?;
        let [embedding]: [Vec<f32>; 1] = embeddings
            .try_into()
            .map_err(|_| Error::Refused("expected exactly one embedding"))?;

        if model != self.model.as_str() {
            return Err(Error::Refused(
                "embedding response came from a different model",
            ));
        }
        if embedding.len() != self.dimensions.get() || !usable_vector(&embedding) {
            return Err(Error::Refused("invalid embedding dimensions or values"));
        }

        Ok(embedding)
    }
}

impl EmbeddingProvider for EmbedClient {
    fn model(&self) -> &NonEmptyText<512> {
        &self.model
    }

    async fn embed(&self, input: &NonEmptyText<512>) -> Result<Vec<f32>, Error> {
        self.fetch_embedding("query", input.as_str()).await
    }
}

pub(super) fn usable_vector(values: &[f32]) -> bool {
    values.iter().all(|value| value.is_finite()) && values.iter().any(|value| *value != 0.0)
}

#[derive(Serialize)]
struct EmbedRequest<'a> {
    model: &'a str,
    input: String,
}

#[derive(Deserialize)]
struct EmbedResponse {
    model: String,
    embeddings: Vec<Vec<f32>>,
}
