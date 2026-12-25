use std::net::Ipv4Addr;
use std::time::Duration;

use anyhow::{Result, ensure};
use release_manifest::MANIFEST_FILE;
use reqwest::{Client, StatusCode, redirect};
use semver::Version;
use serde::Deserialize;
use tokio::runtime::{Builder, Handle};
use url::Url;

use super::Release;

const MAX_BODY: usize = 256 * 1024;
const TIMEOUT: Duration = Duration::from_secs(4);
const INVALID_RELEASE: &str = "invalid release metadata";
const UNAVAILABLE: &str = "release service unavailable";

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: Url,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: Url,
}

pub(super) fn validate_url(url: &Url) -> Result<()> {
    let local_http =
        url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "localhost"));

    ensure!(
        url.scheme() == "https" || local_http,
        "release URLs require HTTPS except on localhost or 127.0.0.1"
    );
    ensure!(
        url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "release URLs must not include credentials, queries or fragments"
    );

    Ok(())
}

// Keep transport and parser diagnostics (which may contain URLs or response data) private.
pub(super) fn fetch(api_url: &Url) -> Result<Release, &'static str> {
    if Handle::try_current().is_ok() {
        return Err("run update checks outside the async runtime");
    }

    let runtime = Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| UNAVAILABLE)?;
    let result = runtime.block_on(request(api_url));
    // A system resolver may outlive the request deadline. Don't join it on the CLI thread.
    runtime.shutdown_background();

    result
}

async fn request(api_url: &Url) -> Result<Release, &'static str> {
    let client = Client::builder()
        .user_agent("athanor-update-check")
        .no_proxy()
        .resolve("localhost", (Ipv4Addr::LOCALHOST, 0).into())
        .redirect(redirect::Policy::none())
        .timeout(TIMEOUT)
        .build()
        .map_err(|_| UNAVAILABLE)?;
    let mut response = client
        .get(api_url.as_str())
        .send()
        .await
        .map_err(|_| UNAVAILABLE)?;

    if response.status() != StatusCode::OK {
        return Err("release service did not return HTTP 200");
    }

    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| UNAVAILABLE)? {
        if chunk.len() > MAX_BODY - body.len() {
            return Err("release response too large");
        }

        body.extend_from_slice(&chunk);
    }

    let release: GithubRelease = serde_json::from_slice(&body).map_err(|_| INVALID_RELEASE)?;

    release.into_release()
}

impl GithubRelease {
    fn into_release(self) -> Result<Release, &'static str> {
        let mut tag = self.tag_name.as_str();

        if let Some(version) = tag.strip_prefix('v') {
            tag = version;
        }

        let latest = Version::parse(tag).map_err(|_| INVALID_RELEASE)?;
        let manifest_url = self
            .assets
            .into_iter()
            .find(|asset| asset.name == MANIFEST_FILE)
            .map(|asset| asset.browser_download_url);
        let release = Release {
            latest,
            release_url: self.html_url,
            manifest_url,
        };
        release.validate_links().map_err(|_| INVALID_RELEASE)?;

        Ok(release)
    }
}
