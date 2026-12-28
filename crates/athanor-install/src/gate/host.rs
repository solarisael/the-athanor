use std::{env, time::Duration};

use anyhow::{Context, Result, anyhow, ensure};
use reqwest::{Url, blocking::Client, redirect, retry};
use serde::{Serialize, de::DeserializeOwned};

fn connection() -> Result<(String, String)> {
    let mut url = env::var("ATHANOR_URL").ok();
    let mut token = env::var("ATHANOR_TOKEN").ok();

    if url.is_none() || token.is_none() {
        let dir = env::var_os("XDG_CONFIG_HOME")
            .filter(|p| !p.is_empty())
            .map(std::path::PathBuf::from)
            .or_else(|| env::home_dir().map(|home| home.join(".config")));
        if let Some(path) = dir.map(|p| p.join("athanor/house.env"))
            && path.try_exists()?
        {
            for item in dotenvy::from_path_iter(path)? {
                let (key, value) = item.map_err(|_| anyhow!("invalid house.env entry"))?;
                match key.as_str() {
                    "ATHANOR_URL" if url.is_none() => url = Some(value),
                    "ATHANOR_TOKEN" if token.is_none() => token = Some(value),
                    _ => {}
                }
            }
        }
    }

    Ok((
        url.unwrap_or_else(|| "http://127.0.0.1:4174".into()),
        token.context("set ATHANOR_TOKEN in the environment or house.env")?,
    ))
}

pub(super) fn post<T: DeserializeOwned>(route: &str, payload: &impl Serialize) -> Result<T> {
    let (origin, token) = connection()?;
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
