use anyhow::{Context, Result, ensure};
use proof_gate::{Query, Receipt, Record, Verdict};
use serde::Serializer as _;
use sha2::{Digest, Sha256, digest::Output};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufReader, BufWriter, Write},
    iter::once,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub(super) fn record(directory: &Path, record: Record) -> Result<Receipt> {
    fs::create_dir_all(directory)?;
    ensure_directory(&directory.symlink_metadata()?, directory)?;
    let repo = Sha256::digest(&record.repo_key);

    // The stable lock is separate from the atomically replaced snapshots.
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path(directory, &repo))?;
    lock.lock()?;

    let red_to_green = super::needs_base(&record)
        && read_tree(&tree_path(directory, &repo, &record.base_tree_sha))?
            .iter()
            .any(|base| {
                base.record.proof_kind == record.proof_kind && base.record.verdict == Verdict::Fail
            });

    let target = tree_path(directory, &repo, &record.git_tree_sha);
    let latest = read_tree(&target)?;
    let receipt = super::stamp(record, red_to_green);
    let next = latest
        .iter()
        .filter(|prior| prior.record.proof_kind != receipt.record.proof_kind)
        .chain(once(&receipt));
    publish(directory, &target, next)?;
    Ok(receipt)
}

pub(super) fn query(directory: &Path, query: Query) -> Result<Vec<Receipt>> {
    let Some(metadata) = optional(directory.symlink_metadata())? else {
        return Ok(Vec::new());
    };
    ensure_directory(&metadata, directory)?;
    let repo = Sha256::digest(&query.repo_key);
    let Some(lock) = optional(File::open(lock_path(directory, &repo)))? else {
        return Ok(Vec::new());
    };
    lock.lock_shared()?;

    let mut receipts = read_tree(&tree_path(directory, &repo, &query.git_tree_sha))?;
    if let Some(base) = query.base_commit_sha {
        receipts.retain(|receipt| receipt.record.base_commit_sha == base);
    }
    receipts.sort_unstable_by(|a, b| a.record.proof_kind.cmp(&b.record.proof_kind));
    Ok(receipts)
}

fn lock_path(directory: &Path, repo: &Output<Sha256>) -> PathBuf {
    directory.join(format!("{repo:x}.lock"))
}

fn tree_path(directory: &Path, repo: &Output<Sha256>, tree: &str) -> PathBuf {
    directory.join(format!("{repo:x}-{:x}.json", Sha256::digest(tree)))
}

fn ensure_directory(metadata: &fs::Metadata, directory: &Path) -> Result<()> {
    ensure!(metadata.is_dir(), "not a directory: {}", directory.display());
    Ok(())
}

fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn read_tree(path: &Path) -> Result<Vec<Receipt>> {
    let Some(file) = optional(File::open(path))? else {
        return Ok(Vec::new());
    };
    serde_json::from_reader(BufReader::new(file))
        .with_context(|| format!("reading {}", path.display()))
}

fn publish<'a>(
    directory: &Path,
    path: &Path,
    receipts: impl Iterator<Item = &'a Receipt>,
) -> Result<()> {
    let mut draft = NamedTempFile::new_in(directory)?;
    let mut serializer = serde_json::Serializer::new(BufWriter::new(&mut draft));
    serializer.collect_seq(receipts)?;
    serializer.into_inner().flush()?;
    draft.as_file().sync_all()?;
    draft.persist(path).map_err(|error| error.error)?;
    #[cfg(unix)]
    File::open(directory)?.sync_all()?;
    Ok(())
}
