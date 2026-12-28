use std::{env, time::Duration};

use anyhow::{Context, Result, anyhow, ensure};
use reqwest::{Url, blocking::Client, redirect, retry};
use serde::{Serialize, de::DeserializeOwned};

pub(super) fn post<T: DeserializeOwned>(route: &str, payload: &impl Serialize) -> Result<T> {
    let origin = env::var("ATHANOR_URL").unwrap_or_else(|_| "http://127.0.0.1:4174".into());
    let mut url = Url::parse(&origin).map_err(|_| anyhow!("invalid ATHANOR_URL"))?;

    ensure!(
        matches!(url.scheme(), "http" | "ws")
            && url.origin().ascii_serialization() == origin.trim_end_matches('/'),
        "expected a bare local Host origin"
    );
    match url.host_str() {
        Some("localhost") => url.set_host(Some("127.0.0.1"))?,
        Some("127.0.0.1" | "[::1]") => (),
        _ => anyhow::bail!("expected a loopback Host"),
    }
    url.set_scheme("http")
        .map_err(|_| anyhow!("invalid Host scheme"))?;
    url.set_path(&format!("/v1/proof/{route}"));

    let token =
        env::var("ATHANOR_TOKEN").context("set ATHANOR_TOKEN to contact the proof store")?;
    let response = Client::builder()
        .no_proxy()
        .redirect(redirect::Policy::none())
        .retry(retry::never())
        .timeout(Duration::from_secs(10))
        .build()?
        .post(url)
        .bearer_auth(token)
        .json(payload)
        .send()?
        .error_for_status()?;
    response.json().context("invalid Host proof reply")
}
