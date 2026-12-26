//! Optional, bounded TypeSafe/Jev judgment client for GIGA, Recall, and Striatum seams.
#![forbid(unsafe_code)]

mod giga_judge;
mod transport;
mod turn;

use std::time::Duration;

use hearth_ids::NonEmptyText;
use url::Url;

pub use giga_judge::GigaJudge;
pub use transport::TransportError;
pub use turn::{TurnJudge, apply_mode, refine_cards, refine_hits};

pub const DEFAULT_ENDPOINT: &str = "https://api.typesafe.ai/v1/systemone";
pub const DEFAULT_MODEL: &str = "jev-latest";

#[derive(Clone)]
pub struct JevClient {
    pub(crate) transport: transport::HttpTransport,
    model: NonEmptyText<64>,
    pub(crate) turn_timeout: Duration,
    pub(crate) giga_timeout: Duration,
}

impl JevClient {
    pub fn new(
        endpoint: Url,
        api_key: String,
        model: NonEmptyText<64>,
        turn_timeout: Duration,
        giga_timeout: Duration,
    ) -> Result<Self, TransportError> {
        let transport = transport::HttpTransport::new(endpoint, api_key)?;
        Ok(Self {
            transport,
            model,
            turn_timeout,
            giga_timeout,
        })
    }

    pub fn model(&self) -> &str {
        self.model.as_str()
    }
    pub fn giga_timeout(&self) -> Duration {
        self.giga_timeout
    }
}

/// The local reader and fallback classifier keep their whole `default` after Jev times out.
pub fn worker_deadline(jev: Option<&JevClient>, default: Duration) -> Duration {
    jev.map_or(default, |client| {
        client.giga_timeout().saturating_add(default)
    })
}
