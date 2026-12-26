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

    pub fn dimensions(&self) -> usize {
        self.dimensions.get()
    }

    /// Borrowed passage for registries that fence the source row themselves.
    pub async fn passage_values(&self, text: &str) -> Result<Vec<f32>, Error> {
        self.fetch_embedding("passage", text).await
    }

    /// Embed stored content using the same model and dimensions as query embedding.
    pub async fn passage(&self, body: NonEmptyText<65_536>) -> Result<Embedding, Error> {
        let values = self.passage_values(body.as_str()).await?;
        Ok(Embedding {
            model: self.model.clone(),
            values,
            input: body,
        })
    }

    async fn fetch_embedding(&self, role: &str, text: &str) -> Result<Vec<f32>, Error> {
        let [vector]: [Vec<f32>; 1] = self
            .request(format!("{role}: {text}"))
            .await?
            .try_into()
            .map_err(|_| Error::Refused("expected exactly one embedding"))?;
        Ok(vector)
    }

    /// One Ollama request per bounded backfill batch, in input order.
    pub async fn passages(
        &self,
        texts: impl ExactSizeIterator<Item = String>,
    ) -> Result<Vec<Vec<f32>>, Error> {
        let count = texts.len();
        let inputs: Vec<_> = texts.map(|text| format!("passage: {text}")).collect();
        let vectors = self.request(inputs).await?;
        if vectors.len() != count {
            return Err(Error::Refused("unexpected embedding count"));
        }
        Ok(vectors)
    }

    async fn request(&self, input: impl Serialize) -> Result<Vec<Vec<f32>>, Error> {
        let response = self
            .http
            .post(self.endpoint.clone())
            .json(&EmbedRequest {
                model: self.model.as_str(),
                input,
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

        if model != self.model.as_str() {
            return Err(Error::Refused(
                "embedding response came from a different model",
            ));
        }
        if embeddings
            .iter()
            .any(|v| v.len() != self.dimensions.get() || !usable_vector(v))
        {
            return Err(Error::Refused("invalid embedding dimensions or values"));
        }

        Ok(embeddings)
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

/// One validated query can rank several local registries without another HTTP call.
pub struct QueryVector<'a> {
    model: &'a str,
    values: Vec<f32>,
}

impl<'a> QueryVector<'a> {
    pub(super) async fn new(
        provider: &'a impl EmbeddingProvider,
        query: &NonEmptyText<512>,
    ) -> Result<Self, Error> {
        let values = provider.embed(query).await?;
        if !usable_vector(&values) {
            return Err(Error::Refused("invalid query embedding"));
        }
        Ok(Self {
            model: provider.model().as_str(),
            values,
        })
    }

    pub async fn optional(
        client: Option<&'a EmbedClient>,
        query: &NonEmptyText<512>,
    ) -> Option<Self> {
        Self::new(client?, query)
            .await
            .map_err(|error| {
                eprintln!("Semantic retrieval unavailable, using lexical search: {error}");
            })
            .ok()
    }

    pub fn model(&self) -> &str {
        self.model
    }

    pub fn values(&self) -> &[f32] {
        &self.values
    }
}

pub(super) fn usable_vector(values: &[f32]) -> bool {
    values.iter().all(|value| value.is_finite()) && values.iter().any(|value| *value != 0.0)
}

#[derive(Serialize)]
struct EmbedRequest<'a, T> {
    model: &'a str,
    input: T,
}

#[derive(Deserialize)]
struct EmbedResponse {
    model: String,
    embeddings: Vec<Vec<f32>>,
}
