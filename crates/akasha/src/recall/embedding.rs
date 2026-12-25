use std::{num::NonZeroUsize, time::Duration};

use reqwest::{Client, Url, redirect::Policy};
use serde::{Deserialize, Serialize};

use crate::{EmbeddingProvider, Error};

/// Passage evidence bound to the exact body sent to the configured model.
pub struct Embedding {
    pub(crate) model: String,
    pub(crate) values: Vec<f32>,
    pub(crate) input: String,
}

/// A reusable Ollama embedding connection pool. The endpoint is Host configuration.
pub struct EmbedClient {
    http: Client,
    endpoint: Url,
    model: String,
    dimensions: NonZeroUsize,
}

impl EmbedClient {
    /// Configure a full `/api/embed` URL. No network call is made here.
    pub fn new(
        endpoint: Url,
        model: String,
        dimensions: NonZeroUsize,
        timeout: Duration,
    ) -> Result<Self, Error> {
        if model.trim().is_empty() || timeout.is_zero() {
            return Err(Error::Refused(
                "embedding model and nonzero timeout are required",
            ));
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
    pub async fn passage(&self, body: &str) -> Result<Embedding, Error> {
        let values = self.fetch_embedding("passage", body).await?;
        Ok(Embedding {
            model: self.model.clone(),
            values,
            input: body.to_owned(),
        })
    }

    async fn fetch_embedding(&self, role: &str, text: &str) -> Result<Vec<f32>, Error> {
        if text.trim().is_empty() {
            return Err(Error::Refused("embedding input is empty"));
        }

        let response = self
            .http
            .post(self.endpoint.clone())
            .json(&EmbedRequest {
                model: &self.model,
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

        if model != self.model {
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
    fn model(&self) -> &str {
        &self.model
    }

    async fn embed(&self, input: String) -> Result<Vec<f32>, Error> {
        self.fetch_embedding("query", &input).await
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
