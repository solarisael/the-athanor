//! Operator settings for the optional embedding provider. Memory text goes only to
//! a loopback or HTTPS endpoint.

use std::{
    ffi::OsString,
    num::{NonZeroU64, NonZeroUsize},
    str::FromStr,
    sync::Arc,
    time::Duration,
};

use akasha::EmbedClient;
use anyhow::{Context, Result, anyhow, bail};
use hearth_ids::NonEmptyText;
use url::Url;

const MAX_EMBED_DIMENSIONS: usize = 16_384;
// House shutdown drains in-flight requests even after write receipts return.
const MAX_EMBED_TIMEOUT_SECS: u64 = 120;

// Values stay raw so that Vault can ignore even malformed ones.
// A doc comment here would replace the `--help` summary of the flattening command.
#[derive(clap::Args)]
pub struct EmbeddingArgs {
    /// Ollama endpoint: loopback HTTP or any HTTPS. A bare origin means `/api/embed`.
    #[arg(long, env = "ATHANOR_EMBED_URL", hide_env_values = true)]
    embed_url: Option<OsString>,
    /// Must match the model name recorded by `athanor-import --embedding-model`.
    #[arg(long, env = "ATHANOR_EMBED_MODEL")]
    embed_model: Option<OsString>,
    /// Vector length the model returns, from 1 to 16384.
    #[arg(long, env = "ATHANOR_EMBED_DIMENSIONS", default_value = "2048")]
    embed_dimensions: OsString,
    /// Whole seconds to wait for each provider request, from 1 to 120.
    #[arg(long, env = "ATHANOR_EMBED_TIMEOUT_SECS", default_value = "10")]
    embed_timeout_secs: OsString,
}

impl EmbeddingArgs {
    /// Returns `None` when neither URL nor model is set. Makes no network call.
    pub fn client(self) -> Result<Option<Arc<EmbedClient>>> {
        let (url, model) = match (self.embed_url, self.embed_model) {
            (None, None) => return Ok(None),
            (Some(url), Some(model)) => (url, model),
            _ => bail!("set both ATHANOR_EMBED_URL and ATHANOR_EMBED_MODEL, or neither"),
        };
        let model: String = parse(model, "ATHANOR_EMBED_MODEL must be UTF-8")?;
        let model = NonEmptyText::parse(model).context("invalid ATHANOR_EMBED_MODEL")?;
        let dimensions: NonZeroUsize = parse(
            self.embed_dimensions,
            "ATHANOR_EMBED_DIMENSIONS must be a positive integer",
        )?;
        let seconds: NonZeroU64 = parse(
            self.embed_timeout_secs,
            "ATHANOR_EMBED_TIMEOUT_SECS must be a positive integer",
        )?;

        if dimensions.get() > MAX_EMBED_DIMENSIONS {
            bail!("ATHANOR_EMBED_DIMENSIONS must be at most {MAX_EMBED_DIMENSIONS}");
        }
        if seconds.get() > MAX_EMBED_TIMEOUT_SECS {
            bail!("ATHANOR_EMBED_TIMEOUT_SECS must be at most {MAX_EMBED_TIMEOUT_SECS} seconds");
        }

        let timeout = Duration::from_secs(seconds.get());
        let client = EmbedClient::new(endpoint(url)?, model, dimensions, timeout)?;

        Ok(Some(Arc::new(client)))
    }
}

// Never echo a rejected value: a malformed URL can still contain a password.
fn parse<T: FromStr>(raw: OsString, refusal: &'static str) -> Result<T> {
    raw.to_str()
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| anyhow!(refusal))
}

fn endpoint(raw: OsString) -> Result<Url> {
    let mut url: Url = parse(raw, "ATHANOR_EMBED_URL must be an absolute URL")?;
    let private = match url.scheme() {
        "https" => true,
        "http" => matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost")),
        _ => false,
    };

    if !private {
        bail!("ATHANOR_EMBED_URL must use HTTPS, or HTTP on 127.0.0.1, [::1] or localhost");
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        bail!("ATHANOR_EMBED_URL must not contain credentials, a query or a fragment");
    }
    if url.path() == "/" {
        url.set_path("/api/embed");
    }

    Ok(url)
}
