//! Each lookup starts from the already-open parent. No manifest-supplied path
//! is ever passed to the filesystem, even when verifying a foreign target.

use std::{
    io::{self, Read, Write},
    path::{self, Path},
};

use anyhow::{Context, Result, ensure};
use cap_fs_ext::{DirExt, FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::{
    ambient_authority,
    fs::{Dir, File, Metadata, OpenOptions},
};
use hearth_ids::Sha256Hex;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{Component, MANIFEST_FILE, MAX_MANIFEST_BYTES, ReleaseManifest, portable};

pub(super) fn open_dir(path: &Path, excluded: Option<&Metadata>) -> Result<Dir> {
    ensure!(
        !path
            .components()
            .any(|part| part == path::Component::ParentDir),
        "parent traversal refused"
    );

    let absolute = path::absolute(path)?;
    let anchor = absolute
        .ancestors()
        .last()
        .context("missing filesystem root")?;
    let mut dir = Dir::open_ambient_dir(anchor, ambient_authority())?;

    for part in absolute.strip_prefix(anchor)? {
        #[cfg(windows)]
        reject_reparse(&dir.symlink_metadata(part)?)?;
        dir = dir.open_dir_nofollow(part)?;

        if let Some(root) = excluded {
            let here = dir.dir_metadata()?;

            ensure!(
                (here.dev(), here.ino()) != (root.dev(), root.ino()),
                "checksum output must be outside the bundle"
            );
        }
    }

    Ok(dir)
}

#[cfg(windows)]
fn reject_reparse(metadata: &Metadata) -> Result<()> {
    use cap_std::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

    ensure!(
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "reparse point refused"
    );
    Ok(())
}

pub(super) fn sums_output<'a>(path: &'a Path, root: &Dir) -> Result<(Dir, &'a str)> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("invalid checksum name")?;
    portable::check_name(name)?;
    let parent = path.parent().context("missing checksum parent")?;
    let output = open_dir(&parent.join("."), Some(&root.dir_metadata()?))?;
    check_output(&output, name)?;

    Ok((output, name))
}

pub(super) fn read(dir: &Dir) -> Result<ReleaseManifest> {
    let file = open_file(dir, MANIFEST_FILE)?;
    let mut json = Vec::new();
    file.take(MAX_MANIFEST_BYTES as u64 + 1)
        .read_to_end(&mut json)?;

    ensure!(
        json.len() <= MAX_MANIFEST_BYTES,
        "release manifest too large"
    );

    serde_json::from_slice(&json).context("invalid release manifest")
}

fn open_file(dir: &Dir, name: &str) -> Result<File> {
    let metadata = dir.symlink_metadata(name)?;

    #[cfg(windows)]
    reject_reparse(&metadata)?;
    ensure!(metadata.is_file(), "not a regular file: {name}");

    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    // A FIFO substituted after the metadata check must not hang the reader.
    #[cfg(unix)]
    cap_std::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK);
    let file = dir.open_with(name, &options)?;
    let opened = file.metadata()?;

    ensure!(
        opened.is_file() && opened.nlink() == 1,
        "not a single regular file: {name}"
    );

    Ok(file)
}

pub(super) fn inventory(root: &Dir, expected: Option<&ReleaseManifest>) -> Result<Vec<Component>> {
    let mut files = Vec::new();
    walk(root, "", 1, expected, &mut files)?;
    portable::validate(&mut files)?;

    Ok(files)
}

fn walk(
    dir: &Dir,
    prefix: &str,
    depth: usize,
    expected: Option<&ReleaseManifest>,
    files: &mut Vec<Component>,
) -> Result<()> {
    ensure!(depth <= portable::MAX_DEPTH, "bundle nested too deeply");

    let before = dir.dir_metadata()?.modified()?;
    let start = files.len();
    for entry in dir.entries()? {
        let name = entry?.file_name();
        let name = name.to_str().context("non-UTF-8 component name")?;
        portable::check_name(name)?;
        let path = format!("{prefix}{name}");

        if path == MANIFEST_FILE {
            open_file(dir, name)?;
            continue;
        }

        let metadata = dir.symlink_metadata(name)?;
        #[cfg(windows)]
        reject_reparse(&metadata)?;

        if metadata.is_dir() {
            let child = dir.open_dir_nofollow(name)?;
            walk(&child, &format!("{path}/"), depth + 1, expected, files)?;
        } else {
            files.push(digest(dir, name, path, expected)?);
        }
    }

    ensure!(files.len() > start, "empty bundle directory: {prefix}");
    ensure!(
        dir.dir_metadata()?.modified()? == before,
        "bundle directory changed: {prefix}"
    );

    Ok(())
}

fn digest(
    dir: &Dir,
    name: &str,
    path: String,
    expected: Option<&ReleaseManifest>,
) -> Result<Component> {
    let file = open_file(dir, name)?;
    let before = file.metadata()?;

    if let Some(manifest) = expected {
        let index = manifest
            .components
            .binary_search_by(|file| file.path.cmp(&path))
            .map_err(|_| anyhow::anyhow!("extra bundle component: {path}"))?;

        ensure!(
            before.len() == manifest.components[index].bytes,
            "length mismatch: {path}"
        );
    }

    let mut sha = Sha256::new();
    let bytes = io::copy(&mut (&file).take(before.len().saturating_add(1)), &mut sha)?;
    let after = file.metadata()?;

    ensure!(
        bytes == before.len() && bytes == after.len() && before.modified()? == after.modified()?,
        "component changed while hashing: {path}"
    );

    Ok(Component {
        path,
        bytes,
        sha256: Sha256Hex::parse(format!("{:x}", sha.finalize()))?,
    })
}

fn check_output(dir: &Dir, name: &str) -> Result<()> {
    match dir.symlink_metadata(name) {
        Ok(_) => {
            open_file(dir, name)?;
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }

    Ok(())
}

pub(super) fn publish(dir: &Dir, name: &str, data: &[u8]) -> Result<()> {
    let temp = format!(".{}.tmp", Uuid::new_v4());
    let mut file = dir.open_with(&temp, OpenOptions::new().create_new(true).write(true))?;
    let written = file.write_all(data).and_then(|()| file.sync_all());
    drop(file);

    if let Err(error) = written.and_then(|()| dir.rename(&temp, dir, name)) {
        dir.remove_file(&temp)
            .with_context(|| format!("cleaning up failed write: {error}"))?;
        return Err(error.into());
    }

    Ok(())
}
