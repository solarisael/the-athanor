//! Synchronous release storage. Hold the installation lock across journal reads,
//! staging and pointer changes. Only the journal decides when to change `current`.

mod bundle;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

pub use bundle::{Release, inspect, stage, verify};
#[cfg(unix)]
use unix as platform;
#[cfg(windows)]
use windows as platform;

use std::{
    fs::File,
    io::{ErrorKind, Read, Write},
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use platform::{Dir, open_file};
use semver::Version;

const MAX_METADATA: usize = 1024 * 1024;

/// Create the installation root if missing. The returned file owns the lock.
pub fn lock(root: &Path) -> Result<File> {
    ensure_dir(root)?;
    lock_file(&root.join("install.lock"))
}

/// Acquire without waiting or truncating another process's lock file.
pub fn lock_file(path: &Path) -> Result<File> {
    let (_dir, leaf) = location(path, false)?;
    let file = open_file(&leaf, true)?;
    file.try_lock().context("exclusive lock unavailable")?;

    Ok(file)
}

pub fn ensure_dir(path: &Path) -> Result<()> {
    directory(path, true)?;
    Ok(())
}

pub fn check_dir(path: &Path) -> Result<()> {
    directory(path, false)?;
    Ok(())
}

/// Only an absent leaf is optional. Invalid parents, links and unreadable files fail.
pub fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    let (_dir, leaf) = location(path, false)?;
    let Some(file) = existing(&leaf)? else {
        return Ok(None);
    };

    let mut bytes = Vec::new();
    file.take(MAX_METADATA as u64 + 1).read_to_end(&mut bytes)?;

    if bytes.len() > MAX_METADATA {
        bail!("installation metadata exceeds 1 MiB");
    }

    Ok(Some(bytes))
}

/// Replace one metadata file in its own directory, never in place.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    if bytes.len() > MAX_METADATA {
        bail!("installation metadata exceeds 1 MiB");
    }

    let (dir, leaf) = location(path, false)?;
    #[cfg(unix)]
    let mut temp = tempfile::NamedTempFile::new_in(dir.path())?;
    // MoveFileEx preserves file attributes. The journal must not inherit TEMPORARY.
    #[cfg(windows)]
    let mut temp = tempfile::Builder::new().make_in(dir.path(), |p| File::create_new(p))?;

    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    drop(existing(&leaf)?);

    dir.replace(temp, &leaf)
}

pub fn remove_file(path: &Path) -> Result<()> {
    let (dir, leaf) = location(path, false)?;

    if existing(&leaf)?.is_some() {
        dir.remove(&leaf)?;
    }

    Ok(())
}

pub fn current(root: &Path) -> Result<Option<String>> {
    let Some(bytes) = read_optional(&root.join("current"))? else {
        return Ok(None);
    };
    let mut version = String::from_utf8(bytes)?;

    if version.pop() != Some('\n') {
        bail!("incomplete current release pointer");
    }
    Version::parse(&version)?;

    Ok(Some(version))
}

/// The journal verifies the target against its stored pin before activation.
pub fn set_current(root: &Path, version: Option<&str>) -> Result<()> {
    let path = root.join("current");
    let Some(version) = version else {
        return remove_file(&path);
    };
    Version::parse(version)?;

    atomic_write(&path, format!("{version}\n").as_bytes())
}

fn directory(path: &Path, create: bool) -> Result<Dir> {
    if path.components().any(|part| part == Component::ParentDir) {
        bail!("parent traversal is not permitted");
    }

    Dir::open(path, create).context("cannot open directory without following links")
}

// Keep the returned parent alive until the last operation on the leaf.
fn location(path: &Path, create: bool) -> Result<(Dir, PathBuf)> {
    let name = path.file_name().context("missing file name")?;
    #[cfg(windows)]
    if name.to_string_lossy().contains([':', '\0']) {
        bail!("invalid file name");
    }

    let dir = directory(path.parent().context("missing parent")?, create)?;
    let leaf = dir.path().join(name);

    Ok((dir, leaf))
}

fn existing(path: &Path) -> Result<Option<File>> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(Some(open_file(path, false)?)),
        Ok(_) => bail!("expected a regular file, not a link or special file"),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
