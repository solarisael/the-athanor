//! Operator settings for the optional TypeSafe/Jev judge provider.
#![forbid(unsafe_code)]

use std::{
    ffi::{OsStr, OsString},
    num::NonZeroU64,
    str::FromStr,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use hearth_ids::NonEmptyText;
use jev_client::{DEFAULT_ENDPOINT, DEFAULT_MODEL, JevClient};
use url::Url;

const MAX_TURN_TIMEOUT_MS: u64 = 5_000;
const MAX_GIGA_TIMEOUT_MS: u64 = 30_000;
const MAX_KEY_BYTES: usize = 4_096;

// Values stay raw so that Vault can ignore even malformed ones.
#[derive(clap::Args)]
pub struct JevArgs {
    /// Explicit opt-in to enable TypeSafe/Jev judgment seams.
    /// Takes 1/0, true/false, yes/no or on/off. Empty means off.
    #[arg(
        long,
        env = "ATHANOR_JEV_ENABLED",
        num_args = 0..=1,
        default_value = "false",
        default_missing_value = "true"
    )]
    jev_enabled: OsString,
    /// TypeSafe bearer credential (required only when ATHANOR_JEV_ENABLED=1).
    #[arg(long, env = "TYPESAFE_API_KEY", hide_env_values = true)]
    jev_api_key: Option<OsString>,
    /// Jev endpoint: HTTPS or loopback HTTP for local mock trials.
    #[arg(long, env = "ATHANOR_JEV_URL", default_value = DEFAULT_ENDPOINT, hide_env_values = true)]
    jev_url: OsString,
    /// Model identifier sent to TypeSafe SystemOne.
    #[arg(long, env = "ATHANOR_JEV_MODEL", default_value = DEFAULT_MODEL)]
    jev_model: OsString,
    /// Turn-time deadline in milliseconds (100..=5000).
    #[arg(long, env = "ATHANOR_JEV_TURN_TIMEOUT_MS", default_value = "1500")]
    jev_turn_timeout_ms: OsString,
    /// Background GIGA deadline in milliseconds (500..=30000).
    #[arg(long, env = "ATHANOR_JEV_GIGA_TIMEOUT_MS", default_value = "12000")]
    jev_giga_timeout_ms: OsString,
}

impl JevArgs {
    /// Returns `None` when disabled. Never echoes credentials on refusal.
    pub fn client(self) -> Result<Option<Arc<JevClient>>> {
        if !enabled(&self.jev_enabled)? {
            return Ok(None);
        }

        let key = self
            .jev_api_key
            .ok_or_else(|| anyhow!("ATHANOR_JEV_ENABLED requires TYPESAFE_API_KEY"))?;
        let api_key = validate_key(key)?;
        let model: String = parse(self.jev_model, "ATHANOR_JEV_MODEL must be UTF-8")?;
        let model = NonEmptyText::parse(model).context("invalid ATHANOR_JEV_MODEL")?;
        let turn_ms = bounded_ms(
            self.jev_turn_timeout_ms,
            100,
            MAX_TURN_TIMEOUT_MS,
            "ATHANOR_JEV_TURN_TIMEOUT_MS must be within 100..=5000",
        )?;
        let giga_ms = bounded_ms(
            self.jev_giga_timeout_ms,
            500,
            MAX_GIGA_TIMEOUT_MS,
            "ATHANOR_JEV_GIGA_TIMEOUT_MS must be within 500..=30000",
        )?;

        let client = JevClient::new(
            endpoint(self.jev_url)?,
            api_key,
            model,
            Duration::from_millis(turn_ms),
            Duration::from_millis(giga_ms),
        )
        .map_err(|_| anyhow!("unable to initialize Jev HTTP transport"))?;

        Ok(Some(Arc::new(client)))
    }
}

fn enabled(raw: &OsStr) -> Result<bool> {
    let text = raw.to_str().map(|text| text.trim().to_ascii_lowercase());

    match text.as_deref() {
        Some("1" | "true" | "yes" | "on") => Ok(true),
        Some("" | "0" | "false" | "no" | "off") => Ok(false),
        _ => bail!("ATHANOR_JEV_ENABLED must be 1 or 0"),
    }
}

fn validate_key(raw: OsString) -> Result<String> {
    let key: String = parse(raw, "TYPESAFE_API_KEY must be UTF-8")?;
    let valid = !key.is_empty()
        && key.len() <= MAX_KEY_BYTES
        && key.trim() == key
        && !key.chars().any(char::is_control);
    if !valid {
        bail!("TYPESAFE_API_KEY must be non-empty printable text without control characters");
    }
    Ok(key)
}

fn bounded_ms(raw: OsString, min: u64, max: u64, refusal: &'static str) -> Result<u64> {
    let value: NonZeroU64 = parse(raw, refusal)?;
    let ms = value.get();
    if !(min..=max).contains(&ms) {
        bail!("{refusal}");
    }
    Ok(ms)
}

fn parse<T: FromStr>(raw: OsString, refusal: &'static str) -> Result<T> {
    raw.to_str()
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| anyhow!(refusal))
}

fn endpoint(raw: OsString) -> Result<Url> {
    let url: Url = parse(raw, "ATHANOR_JEV_URL must be an absolute URL")?;
    let allowed = match url.scheme() {
        "https" => true,
        "http" => matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost")),
        _ => false,
    };
    if !allowed {
        bail!("ATHANOR_JEV_URL must use HTTPS, or HTTP on 127.0.0.1, [::1] or localhost");
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        bail!("ATHANOR_JEV_URL must not contain credentials, a query or a fragment");
    }
    Ok(url)
}
