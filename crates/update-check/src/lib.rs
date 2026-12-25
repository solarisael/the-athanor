//! Advisory release information only. Neither the API nor the cache authorizes installation.

mod github;

use std::path::Path;
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result};
use semver::Version;
use serde::{Deserialize, Serialize};
use url::Url;

pub const DEFAULT_API_URL: &str =
    "https://api.github.com/repos/solarisael/the-athanor/releases/latest";
pub const DEFAULT_TTL_SECS: u64 = 6 * 60 * 60;
const CACHE_FILE: &str = "update-check.json";

#[derive(Debug, Serialize)]
pub struct Report {
    pub cached: bool,
    #[serde(flatten)]
    pub status: Status,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Status {
    Current,
    UpdateAvailable {
        latest: Version,
        release_url: String,
        manifest_url: Option<String>,
    },
    OfflineOrUnavailable {
        reason: &'static str,
    },
}

// Cache the release, not the verdict: the installed version can change during the TTL.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cache {
    api_url: Url,
    checked_at: u64,
    ttl_secs: u64,
    release: Release,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Release {
    latest: Version,
    release_url: Url,
    manifest_url: Option<Url>,
}

/// Synchronous CLI check. A cache miss performs one bounded request outside Tokio
/// and atomically replaces the last success. Zero TTL forces a refresh.
pub fn check(root: &Path, installed: &Version, api_url: &str, ttl_secs: u64) -> Result<Report> {
    let api_url = Url::parse(api_url).context("invalid releases API URL")?;
    github::validate_url(&api_url)?;
    let path = root.join(CACHE_FILE);

    if let Some(entry) = read_fresh(&path, Some(ttl_secs))?
        && entry.api_url == api_url
    {
        return Ok(entry.release.compare(installed, true));
    }

    let release = match github::fetch(&api_url) {
        Ok(release) => release,
        Err(reason) => {
            return Ok(Report {
                cached: false,
                status: Status::OfflineOrUnavailable { reason },
            });
        }
    };

    let entry = Cache {
        api_url,
        checked_at: UNIX_EPOCH.elapsed()?.as_secs(),
        ttl_secs,
        release,
    };
    release_store::atomic_write(&path, &serde_json::to_vec(&entry)?)?;

    Ok(entry.release.compare(installed, false))
}

/// For status and doctor: only read a fresh result, never contact the network.
pub fn cached(root: &Path, installed: &Version) -> Result<Option<Report>> {
    let entry = read_fresh(&root.join(CACHE_FILE), None)?;

    Ok(entry.map(|entry| entry.release.compare(installed, true)))
}

fn read_fresh(path: &Path, ttl_secs: Option<u64>) -> Result<Option<Cache>> {
    let Some(bytes) = release_store::read_optional(path)? else {
        return Ok(None);
    };
    // Corrupt advisory data is a miss, never a reason to follow a link or ignore an I/O error.
    let Ok(entry) = serde_json::from_slice::<Cache>(&bytes) else {
        return Ok(None);
    };
    let now = UNIX_EPOCH.elapsed()?.as_secs();
    let max_age = ttl_secs.map_or(entry.ttl_secs, |ttl| ttl.min(entry.ttl_secs));

    if now
        .checked_sub(entry.checked_at)
        .is_none_or(|age| age >= max_age)
    {
        return Ok(None);
    }
    if github::validate_url(&entry.api_url).is_err() || entry.release.validate_links().is_err() {
        return Ok(None);
    }

    Ok(Some(entry))
}

impl Release {
    fn validate_links(&self) -> Result<()> {
        github::validate_url(&self.release_url)?;

        if let Some(url) = &self.manifest_url {
            github::validate_url(url)?;
        }

        Ok(())
    }

    fn compare(self, installed: &Version, cached: bool) -> Report {
        let status = if self.latest.cmp_precedence(installed).is_gt() {
            Status::UpdateAvailable {
                latest: self.latest,
                release_url: self.release_url.into(),
                manifest_url: self.manifest_url.map(String::from),
            }
        } else {
            Status::Current
        };

        Report { cached, status }
    }
}
