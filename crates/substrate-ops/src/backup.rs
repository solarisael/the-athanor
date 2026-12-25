//! Explicit, blocking PostgreSQL backups. Durable writes do not invoke this module.
use chrono::{SecondsFormat, Utc};
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    num::NonZeroUsize,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};
use tempfile::TempPath;
use url::Url;

const DUMP: &str = "database.dump";
const MANIFEST: &str = "manifest.json";
const VERSION: u32 = 1;
const STAMP: &str = "%Y%m%dT%H%M%S%.9f";
const RANDOM_CHARS: usize = 6;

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
        stderr: ToolDiagnostic,
    },
}

/// Server errors can include SQL and private records. Inspect only in a trusted context.
pub struct ToolDiagnostic(pub Vec<u8>);

impl std::fmt::Debug for ToolDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} bytes of private stderr", self.0.len())
    }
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
/// Publication and retention share a file lock per database endpoint.
pub fn backup(
    pg: &PgResolution,
    output: &Path,
    keep: NonZeroUsize,
) -> Result<PathBuf, BackupError> {
    let endpoint = (&pg.host, pg.url.port().unwrap_or(5432), &pg.database);
    let endpoint = serde_json::to_vec(&endpoint)?;
    let prefix = format!("athanor-v1-{:x}-", Sha256::digest(&endpoint));

    // Serialize snapshots too: a slower dump must not retire a newer snapshot.
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(output.join(format!(".{prefix}lock")))?;
    lock.lock()?;

    let stage = tempfile::Builder::new()
        .prefix(".backup-")
        .rand_bytes(RANDOM_CHARS)
        .tempdir_in(output)?;
    let dump = stage.path().join(DUMP);

    pg.run("pg_dump", |cmd| {
        cmd.args([
            "--format=custom",
            "--no-owner",
            "--no-acl",
            "--no-password",
            "--file",
        ])
        .arg(&dump)
        .arg("--dbname")
        .arg(pg.url.as_str());
    })?;
    pg.toc(&dump)?;
    fs::OpenOptions::new().write(true).open(&dump)?.sync_all()?;

    let created = Utc::now();
    let manifest = Manifest {
        version: VERSION,
        database: pg.database.clone(),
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
        created.format(STAMP),
        stage
            .path()
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
    ));
    #[cfg(unix)]
    fs::File::open(stage.path())?.sync_all()?;
    fs::rename(stage.path(), &bundle)?;
    drop(stage.keep());

    // The new directory entry must be durable before an older copy can disappear.
    #[cfg(unix)]
    fs::File::open(output)?.sync_all()?;
    rotate(output, &prefix, &bundle, keep, &manifest.database)?;

    Ok(bundle.join(MANIFEST))
}

/// Replace objects present in a trusted archive in one PostgreSQL transaction.
/// The destination must already have the v1 extensions. Drain other writers first.
/// The manifest checksum detects corruption, not authenticity.
pub fn restore(pg: &PgResolution, manifest_path: &Path, confirm: &str) -> Result<(), BackupError> {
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

fn rotate(
    output: &Path,
    prefix: &str,
    published: &Path,
    keep: NonZeroUsize,
    database: &str,
) -> Result<(), BackupError> {
    let mut bundles = Vec::new();

    for entry in fs::read_dir(output)? {
        let entry = entry?;
        let path = entry.path();

        if path == published || !entry.file_type()?.is_dir() {
            continue;
        }

        // A renamed safety copy or an unrelated directory isn't ours to retire.
        let name = entry.file_name();
        let Some((stamp, nonce)) = name
            .to_str()
            .and_then(|s| s.strip_prefix(prefix))
            .and_then(|s| s.split_once("-.backup-"))
        else {
            continue;
        };

        if nonce.len() != RANDOM_CHARS || !nonce.bytes().all(|b| b.is_ascii_alphanumeric()) {
            continue;
        }

        let manifest: Manifest = serde_json::from_reader(fs::File::open(path.join(MANIFEST))?)?;
        let created = chrono::DateTime::parse_from_rfc3339(&manifest.created_at)
            .map_err(|_| BackupError::Refused("invalid backup timestamp"))?;
        let expected = created.with_timezone(&Utc).format(STAMP).to_string();

        if (
            manifest.version,
            manifest.database.as_str(),
            expected.as_str(),
        ) != (VERSION, database, stamp)
        {
            return Err(BackupError::Refused(
                "backup directory and manifest disagree",
            ));
        }

        bundles.push(path);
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
pub struct PgResolution {
    bin: PathBuf,
    url: Url,
    host: String,
    database: String,
    password: Option<String>,
}

impl PgResolution {
    /// Supply a trusted directory containing both PostgreSQL clients.
    pub fn new(raw: &str, bin: PathBuf) -> Result<Self, BackupError> {
        if !bin.is_absolute() {
            return Err(BackupError::Refused("PG_BIN_DIR must be absolute"));
        }
        let mut url =
            Url::parse(raw).map_err(|_| BackupError::Refused("invalid PostgreSQL URL"))?;
        let host = resolve_host(&url)?;
        let path = url.path().strip_prefix('/').unwrap_or_default();
        let database = decode_url_field(path)?;

        // PostgreSQL truncates longer identifiers, invalidating the confirmation.
        if !(1..=63).contains(&database.len()) || database.contains('\0') {
            return Err(BackupError::Refused("invalid PostgreSQL database name"));
        }

        let password = url.password().map(decode_url_field).transpose()?;
        url.set_password(None)
            .map_err(|()| BackupError::Refused("invalid PostgreSQL URL authority"))?;

        Ok(Self {
            bin,
            url,
            host,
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
        // Inherit no libpq defaults, including options added by newer clients.
        cmd.env_clear().stdin(Stdio::null()).env("LC_ALL", "C");
        if let Some(password) = &self.password {
            cmd.env("PGPASSWORD", password);
        }
        args(&mut cmd);
        let output = cmd.output()?;

        if !output.status.success() {
            return Err(BackupError::Command {
                tool,
                status: output.status,
                stderr: ToolDiagnostic(output.stderr),
            });
        }
        Ok(output)
    }

    fn toc(&self, dump: &Path) -> Result<String, BackupError> {
        let output = self.run("pg_restore", |cmd| {
            cmd.args(["--list", "--"]).arg(dump);
        })?;
        let toc = String::from_utf8(output.stdout)
            .map_err(|_| BackupError::Refused("archive TOC is not UTF-8"))?;

        // pg_restore accepts an empty selection and exits successfully.
        if !restore_entries(&toc).any(|line| line.starts_with(|c: char| c.is_ascii_digit())) {
            return Err(BackupError::Refused("archive has no restorable entries"));
        }

        Ok(toc)
    }
}

fn resolve_host(url: &Url) -> Result<String, BackupError> {
    const UNSUPPORTED: BackupError =
        BackupError::Refused("unsupported PostgreSQL URL scheme or options");

    if !["postgres", "postgresql"].contains(&url.scheme()) || url.fragment().is_some() {
        return Err(UNSUPPORTED);
    }

    let authority = decode_url_field(url.host_str().ok_or(UNSUPPORTED)?)?;
    let mut socket = None;

    // Unlike form-urlencoded query parsing, libpq treats '+' as a literal.
    for option in url.query().into_iter().flat_map(|q| q.split('&')) {
        let (key, value) = option.split_once('=').ok_or(UNSUPPORTED)?;

        match (key, socket.as_ref()) {
            ("sslmode" | "connect_timeout" | "application_name", _) => continue,
            ("host", None) => {
                let path = decode_url_field(value)?;

                if !path.starts_with('/')
                    || !["localhost", "127.0.0.1", "[::1]"].contains(&authority.as_str())
                {
                    return Err(UNSUPPORTED);
                }

                socket = Some(path);
            }
            _ => return Err(UNSUPPORTED),
        }
    }

    // A failover list cannot name one restore target or retention namespace.
    let host = socket.unwrap_or(authority);

    if host.contains([',', '\0']) {
        return Err(UNSUPPORTED);
    }

    Ok(host)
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
        for line in restore_entries(toc) {
            writeln!(list, "{line}")?;
        }
        Ok(Self(list.into_temp_path()))
    }
}

fn restore_entries(toc: &str) -> impl Iterator<Item = &str> {
    toc.lines().filter(|line| !is_v1_extension(line))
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
