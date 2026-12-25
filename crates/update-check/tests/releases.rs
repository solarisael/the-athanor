use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use semver::Version;
use serde_json::{Value, json};
use tempfile::tempdir;
use update_check::{Report, Status, cached, check};

const RELEASE: &str = r#"{
    "tag_name":"v1.10.0",
    "html_url":"https://example.org/tag/v1.10.0",
    "body":"private-marker",
    "assets":[
        {"name":"archive.zip","browser_download_url":"https://example.org/archive.zip"},
        {"name":"release-manifest.json","browser_download_url":"https://example.org/download/manifest"}
    ]
}"#;
const CACHE: &str = "update-check.json";

// Connection-close framing means the client can't rely on Content-Length to limit the body.
fn serve_once(socket: &TcpListener, status: &str, body: &str) -> Result<()> {
    let start = Instant::now();
    let mut stream = loop {
        match socket.accept() {
            Ok((stream, _)) => break stream,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                ensure!(
                    start.elapsed() < Duration::from_secs(5),
                    "missing release request"
                );
                thread::sleep(Duration::from_millis(2));
            }
            Err(error) => return Err(error.into()),
        }
    };
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut lines = BufReader::new(&stream).lines();
    let first = lines.next().context("missing request line")??;
    assert_eq!(first, "GET /latest HTTP/1.1");

    for header in lines {
        let header = header?;

        if header.is_empty() {
            break;
        }

        let (name, _) = header.split_once(':').context("invalid header")?;
        assert!(matches!(
            name.to_ascii_lowercase().as_str(),
            "host" | "user-agent" | "accept" | "connection"
        ));
    }

    write!(
        stream,
        "HTTP/1.1 {status}\r\nConnection: close\r\n\r\n{body}"
    )?;

    Ok(())
}

fn exchange(root: &Path, installed: &str, status: &str, body: &str) -> Result<(String, Report)> {
    let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    socket.set_nonblocking(true)?;
    let api = format!("http://localhost:{}/latest", socket.local_addr()?.port());
    let version = Version::parse(installed)?;
    let report = thread::scope(|scope| -> Result<Report> {
        let server = scope.spawn(|| serve_once(&socket, status, body));
        let result = check(root, &version, &api, 600);
        server
            .join()
            .map_err(|_| anyhow::anyhow!("loopback server failed"))??;

        result
    })?;

    Ok((api, report))
}

#[test]
fn compares_semver_and_reuses_release_after_upgrade_without_network() -> Result<()> {
    let root = tempdir()?;
    let root = root.path();
    let (api, report) = exchange(root, "1.9.9", "200 OK", RELEASE)?;
    assert_eq!(
        serde_json::to_value(report)?,
        json!({
            "cached":false, "status":"update_available", "latest":"1.10.0",
            "release_url":"https://example.org/tag/v1.10.0",
            "manifest_url":"https://example.org/download/manifest"
        })
    );
    assert!(!fs::read_to_string(root.join(CACHE))?.contains("private-marker"));

    // The listener is already gone. A network request would now be unavailable.
    let version = Version::new(1, 9, 9);
    let hit = check(root, &version, &api, 600)?;
    assert!(hit.cached && matches!(hit.status, Status::UpdateAvailable { .. }));
    let upgraded = Version::new(1, 10, 0);
    let fresh = cached(root, &upgraded)?.context("missing update information")?;
    assert!(fresh.cached && matches!(fresh.status, Status::Current));

    let bypass = check(root, &version, &api, 0)?;
    assert!(!bypass.cached && matches!(bypass.status, Status::OfflineOrUnavailable { .. }));
    let other = check(root, &version, &format!("{api}/other"), 600)?;
    assert!(matches!(other.status, Status::OfflineOrUnavailable { .. }));
    assert!(
        cached(root, &version)?.is_some(),
        "failed requests displaced last success"
    );

    Ok(())
}

#[test]
fn same_older_and_build_only_changes_are_current() -> Result<()> {
    for tag in ["1.10.0", "v1.9.0", "1.10.0+repack", "1.10.0-rc.1"] {
        let root = tempdir()?;
        let body = json!({"tag_name":tag, "html_url":"https://example.org/tag"});
        let (_, report) = exchange(root.path(), "1.10.0", "200 OK", &body.to_string())?;
        assert!(
            matches!(report.status, Status::Current),
            "{tag}: {report:?}"
        );
    }

    Ok(())
}

#[test]
fn bad_responses_are_unavailable_not_cached_or_echoed() -> Result<()> {
    for (status, body) in [
        ("200 OK", "not json: private-marker".to_owned()),
        ("200 OK", RELEASE.replace("v1.10.0", "vv1.10.0")),
        (
            "200 OK",
            RELEASE.replace("https://example.org/tag", "http://example.org/tag"),
        ),
        (
            "200 OK",
            RELEASE.replace(
                "https://example.org/download",
                "https://user:private-marker@example.org/download",
            ),
        ),
        ("403 Forbidden", RELEASE.to_owned()),
    ] {
        let root = tempdir()?;
        let (_, report) = exchange(root.path(), "1.0.0", status, &body)?;
        assert!(matches!(report.status, Status::OfflineOrUnavailable { .. }));
        assert!(!serde_json::to_string(&report)?.contains("private-marker"));
        assert!(!root.path().join(CACHE).try_exists()?);
    }

    Ok(())
}

#[test]
fn valid_json_one_byte_over_limit_is_not_truncated_to_success() -> Result<()> {
    let root = tempdir()?;
    let mut padded = RELEASE.to_owned();
    padded.extend(std::iter::repeat_n(' ', 256 * 1024 + 1 - RELEASE.len()));
    let (_, report) = exchange(root.path(), "1.0.0", "200 OK", &padded)?;
    assert!(matches!(
        report.status,
        Status::OfflineOrUnavailable {
            reason: "release response too large"
        }
    ));
    assert!(!root.path().join(CACHE).try_exists()?);

    Ok(())
}

#[test]
fn refuses_redirect_without_contacting_target() -> Result<()> {
    let target = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    target.set_nonblocking(true)?;
    let redirect = format!(
        "302 Found\r\nLocation: http://{}/redirect",
        target.local_addr()?
    );
    let root = tempdir()?;
    let (_, report) = exchange(root.path(), "1.0.0", &redirect, RELEASE)?;
    assert!(matches!(report.status, Status::OfflineOrUnavailable { .. }));
    assert!(matches!(target.accept(), Err(error) if error.kind() == ErrorKind::WouldBlock));

    Ok(())
}

#[test]
fn unsafe_endpoints_are_configuration_errors_not_offline_results() -> Result<()> {
    let root = tempdir()?;
    for api in [
        "http://example.org",
        "http://localhost.example.org",
        "http://127.0.0.1@example.org",
        "https://user:private-marker@example.org",
        "http://localhost/?token=private-marker",
        "file:///tmp/release",
    ] {
        let error = check(root.path(), &Version::new(1, 0, 0), api, 60)
            .err()
            .context("unsafe API URL accepted")?;
        assert!(!format!("{error:#}").contains("private-marker"));
    }

    Ok(())
}

#[test]
fn stale_future_corrupt_and_unsafe_cache_entries_are_misses() -> Result<()> {
    let root = tempdir()?;
    let root = root.path();
    let (api, _) = exchange(root, "1.0.0", "200 OK", RELEASE)?;
    let version = Version::new(1, 0, 0);
    let path = root.join(CACHE);
    let original = fs::read_to_string(&path)?;
    let mut entry: Value = serde_json::from_str(&original)?;
    assert!(cached(root, &version)?.is_some());

    for timestamp in [0, u64::MAX] {
        entry["checked_at"] = json!(timestamp);
        fs::write(&path, serde_json::to_vec(&entry)?)?;
        assert!(cached(root, &version)?.is_none());
        assert!(matches!(
            check(root, &version, &api, 600)?.status,
            Status::OfflineOrUnavailable { .. }
        ));
    }

    fs::write(
        &path,
        original.replace("https://example.org/tag", "javascript:bad"),
    )?;
    assert!(cached(root, &version)?.is_none());
    fs::write(&path, b"truncated")?;
    assert!(cached(root, &version)?.is_none());

    Ok(())
}

#[cfg(unix)]
#[test]
fn refuses_symlinked_cache_and_root_even_with_zero_ttl() -> Result<()> {
    use std::os::unix::fs::symlink;

    let root = tempdir()?;
    let outside = tempdir()?;
    let file = outside.path().join("sentinel");
    fs::write(&file, "untouched")?;
    symlink(&file, root.path().join(CACHE))?;
    let alias = root.path().join("alias");
    symlink(outside.path(), &alias)?;
    let version = Version::new(1, 0, 0);

    for dir in [root.path(), alias.as_path()] {
        assert!(cached(dir, &version).is_err());
        assert!(check(dir, &version, "http://127.0.0.1:0/", 0).is_err());
    }
    assert_eq!(fs::read_to_string(file)?, "untouched");

    Ok(())
}
