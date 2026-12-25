//! Explicit, blocking PostgreSQL backups. Durable writes do not invoke this module.
use chrono::{SecondsFormat, Utc};
use percent_encoding::percent_decode_str;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env, fs, io,
    num::NonZeroUsize,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
use tempfile::TempPath;

const DUMP: &str = "database.dump";
const MANIFEST: &str = "manifest.json";
const VERSION: u32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error("backup I/O: {0}")]
    Io(#[from] io::Error),
    #[error("backup manifest: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Refused(&'static str),
    #[error("{tool} exited unsuccessfully ({status})")]
    Command {
        tool: &'static str,
        status: std::process::ExitStatus,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    database: String,
    created_at: String,
    archive: Archive,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    bytes: u64,
    sha256: String,
}

/// Publish a custom-format dump and v1 manifest together, then retire older bundles.
/// The output directory must be trusted and accessible only to authorized operators.
/// Retention is per database endpoint; serialize backups per endpoint.
pub fn backup(
    database_url: &str,
    output: &Path,
    keep: NonZeroUsize,
) -> Result<PathBuf, BackupError> {
    let pg = PgResolution::new(database_url)?;
    let socket = pg.url.query_pairs().filter(|(key, _)| key == "host").last();
    let host = socket
        .as_ref()
        .map_or(pg.url.host_str().unwrap_or_default(), |(_, host)| {
            host.as_ref()
        });
    let endpoint = (host, pg.url.port().unwrap_or(5432), &pg.database);
    let endpoint = serde_json::to_vec(&endpoint)?;
    let prefix = format!("athanor-v1-{:x}-", Sha256::digest(&endpoint));
    let created = Utc::now();
    let stage = tempfile::Builder::new()
        .prefix(".backup-")
        .tempdir_in(output)?;
    let dump = stage.path().join(DUMP);

    pg.run("pg_dump", |cmd| {
        cmd.args(["--format=custom", "--no-password", "--file"])
            .arg(&dump)
            .arg("--dbname")
            .arg(pg.url.as_str());
    })?;
    pg.toc(&dump)?;
    fs::OpenOptions::new().write(true).open(&dump)?.sync_all()?;

    let manifest = Manifest {
        version: VERSION,
        database: pg.database,
        created_at: created.to_rfc3339_opts(SecondsFormat::Nanos, true),
        archive: fingerprint(&dump)?,
    };
    let manifest_file = fs::File::create(stage.path().join(MANIFEST))?;
    serde_json::to_writer_pretty(&manifest_file, &manifest)?;
    manifest_file.sync_all()?;
    drop(manifest_file);

    // Keep the private directory's permissions and publish both files in one rename.
    let bundle = output.join(format!(
        "{prefix}{}-{}",
        created.format("%Y%m%dT%H%M%S%.9f"),
        stage
            .path()
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
    ));
    fs::rename(stage.path(), &bundle)?;
    rotate(output, &prefix, &bundle, keep)?;
    Ok(bundle.join(MANIFEST))
}

/// Replace objects present in a trusted archive in one PostgreSQL transaction.
/// The destination must already have the v1 extensions. Drain other writers first.
/// The manifest checksum detects corruption, not authenticity.
pub fn restore(database_url: &str, manifest_path: &Path, confirm: &str) -> Result<(), BackupError> {
    let pg = PgResolution::new(database_url)?;

    if confirm != pg.database {
        return Err(BackupError::Refused(
            "confirmation does not match target database",
        ));
    }

    let manifest: Manifest = serde_json::from_slice(&fs::read(manifest_path)?)?;
    if (manifest.version, manifest.database.as_str()) != (VERSION, pg.database.as_str()) {
        return Err(BackupError::Refused(
            "manifest version or database mismatch",
        ));
    }

    let dump = manifest_path.with_file_name(DUMP);
    if fingerprint(&dump)? != manifest.archive {
        return Err(BackupError::Refused("dump size or checksum mismatch"));
    }

    let toc = pg.toc(&dump)?;
    let list = TempList::without_v1_extensions(&toc)?;
    pg.run("pg_restore", |cmd| {
        cmd.args([
            "--no-password",
            "--clean",
            "--if-exists",
            "--no-owner",
            "--no-acl",
            "--single-transaction",
            "--use-list",
        ])
        .arg(&*list.0)
        .arg("--dbname")
        .arg(pg.url.as_str())
        .arg("--")
        .arg(&dump);
    })?;
    Ok(())
}

fn fingerprint(path: &Path) -> io::Result<Archive> {
    let mut hash = Sha256::new();
    let bytes = io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(Archive {
        bytes,
        sha256: format!("{:x}", hash.finalize()),
    })
}

fn rotate(output: &Path, prefix: &str, published: &Path, keep: NonZeroUsize) -> io::Result<()> {
    let mut bundles = Vec::new();
    for entry in fs::read_dir(output)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with(prefix) && entry.file_type()?.is_dir() {
            let path = entry.path();
            if path != published {
                bundles.push(path);
            }
        }
    }
    bundles.sort_unstable();
    for path in bundles.into_iter().rev().skip(keep.get() - 1) {
        // Never recursively delete unrelated contents, even if the name matches.
        fs::remove_file(path.join(MANIFEST))?;
        fs::remove_file(path.join(DUMP))?;
        fs::remove_dir(path)?;
    }
    Ok(())
}

// Owns the connection arguments and client executable directory for one operation.
// Each child is waited before returning, so temporary paths outlive their consumers.
struct PgResolution {
    bin: PathBuf,
    url: Url,
    database: String,
    password: Option<String>,
}

impl PgResolution {
    fn new(raw: &str) -> Result<Self, BackupError> {
        let mut url =
            Url::parse(raw).map_err(|_| BackupError::Refused("invalid PostgreSQL URL"))?;
        // libpq treats commas as failover addresses, even in a socket option.
        let mut socket = None;
        let supported_options = url.query_pairs().all(|(key, value)| match key.as_ref() {
            "host" => {
                value.starts_with('/') && !value.contains(',') && socket.replace(value).is_none()
            }
            "sslmode" | "connect_timeout" | "application_name" => true,
            _ => false,
        });
        let postgres_scheme = ["postgres", "postgresql"].contains(&url.scheme());
        if (supported_options, postgres_scheme, url.fragment()) != (true, true, None) {
            return Err(BackupError::Refused(
                "unsupported PostgreSQL URL scheme or options",
            ));
        }

        let path = url.path().strip_prefix('/').unwrap_or_default();
        let database = decode_url_field(path)?;
        if database.is_empty() {
            return Err(BackupError::Refused(
                "PostgreSQL URL requires an explicit database",
            ));
        }

        let password = url.password().map(decode_url_field).transpose()?;
        url.set_password(None)
            .map_err(|()| BackupError::Refused("invalid PostgreSQL URL authority"))?;
        let bin = env::var_os("PG_BIN_DIR")
            .map(PathBuf::from)
            .unwrap_or_default();
        Ok(Self {
            bin,
            url,
            database,
            password,
        })
    }

    fn run(
        &self,
        tool: &'static str,
        args: impl FnOnce(&mut Command),
    ) -> Result<Output, BackupError> {
        let mut cmd = Command::new(self.bin.join(tool));
        cmd.stdin(Stdio::null())
            .env_remove("PGSERVICE")
            .env_remove("PGHOSTADDR")
            .env_remove("PGHOST")
            .env_remove("PGPORT")
            .env("LC_ALL", "C");
        if let Some(password) = &self.password {
            cmd.env("PGPASSWORD", password);
        }
        args(&mut cmd);
        let output = cmd.output()?;

        // Server and tool diagnostics can contain arbitrary data; do not echo them.
        if !output.status.success() {
            return Err(BackupError::Command {
                tool,
                status: output.status,
            });
        }
        Ok(output)
    }

    fn toc(&self, dump: &Path) -> Result<String, BackupError> {
        let output = self.run("pg_restore", |cmd| {
            cmd.args(["--list", "--"]).arg(dump);
        })?;
        String::from_utf8(output.stdout)
            .map_err(|_| BackupError::Refused("archive TOC is not UTF-8"))
    }
}

fn decode_url_field(value: &str) -> Result<String, BackupError> {
    percent_decode_str(value)
        .decode_utf8()
        .map(|text| text.into_owned())
        .map_err(|_| BackupError::Refused("PostgreSQL URL contains invalid UTF-8"))
}

// pg_restore must reopen the list by path; TempPath owns deletion, not an open handle.
struct TempList(TempPath);

impl TempList {
    fn without_v1_extensions(toc: &str) -> io::Result<Self> {
        use io::Write;

        let mut list = tempfile::NamedTempFile::new()?;
        for line in toc.lines().filter(|line| !is_v1_extension(line)) {
            writeln!(list, "{line}")?;
        }
        Ok(Self(list.into_temp_path()))
    }
}

fn is_v1_extension(line: &str) -> bool {
    let entry = line.split_once(';').map_or("", |(_, entry)| entry);
    let mut words = entry.split_whitespace().skip(2);
    let description = (words.next(), words.next(), words.next(), words.next());
    let extensions = ["pgcrypto", "pg_trgm", "ltree"];
    match description {
        (Some("EXTENSION"), Some("-"), Some(name), _)
        | (Some("COMMENT"), Some("-"), Some("EXTENSION"), Some(name)) => extensions.contains(&name),
        _ => false,
    }
}
