use std::{
    fs,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use hearth_ids::RoomKey;

use super::{Entry, Key, branch_source};
use crate::Archive;

/// An archive beneath a caller-owned, trusted root directory.
#[derive(Clone)]
pub struct FileArchive {
    directory: PathBuf,
}

impl FileArchive {
    pub fn new(root: &Path, room: &RoomKey) -> Self {
        Self {
            directory: root.join(room.as_str()),
        }
    }

    fn path(&self, key: Key) -> Result<PathBuf> {
        let name = match key {
            Key::Unit(seq) => format!("unit-{}", i64::try_from(seq)?),
            Key::Node(span) => format!("node-{}-{}", span.level(), span.first()),
        };

        if !self.directory.symlink_metadata()?.is_dir() {
            bail!("invalid Orihon room directory");
        }
        Ok(self.directory.join(name))
    }

    fn read_entry(&self, key: Key) -> Result<Entry> {
        let path = self.path(key)?;

        if !path.symlink_metadata()?.is_file() {
            bail!("invalid Orihon entry file");
        }

        let mut content = String::new();
        let limit = crate::MAX_BODY_BYTES + 4096;
        fs::File::open(&path)?
            .take(limit as u64 + 1)
            .read_to_string(&mut content)?;

        if content.len() > limit {
            anyhow::bail!("Orihon file too large");
        }
        let (header, _) = content.split_once('\n').context("missing Orihon header")?;
        let (address, digest, source): (String, String, Option<String>) =
            serde_json::from_str(header)?;

        if address != address_of(&path)? {
            bail!("wrong Orihon room or coordinate");
        }
        content.drain(..=header.len());

        Entry::verified(key, content, source, digest)
    }

    // Verify immediate links only; a parent never needs to expand its entire subtree.
    fn check_sources(&self, entry: &Entry) -> Result<()> {
        let span = match entry.key {
            Key::Unit(seq) => {
                if let Some(previous) = seq.checked_sub(1) {
                    self.read_entry(Key::Unit(previous))?;
                }
                return Ok(());
            }
            Key::Node(span) => span,
        };

        let expected = match span.children() {
            Some([left, right]) => branch_source(
                &self.read_entry(Key::Node(left))?,
                &self.read_entry(Key::Node(right))?,
            ),
            None => self.read_entry(Key::Unit(span.first()))?.digest,
        };

        if entry.source.as_ref() != Some(&expected) {
            bail!("Orihon source mismatch");
        }
        Ok(())
    }
}

fn address_of(path: &Path) -> Result<String> {
    let room = path
        .parent()
        .and_then(Path::file_name)
        .context("missing room")?;
    let file = path.file_name().context("missing coordinate")?;
    Ok(format!("{}/{}", room.display(), file.display()))
}

impl Archive for FileArchive {
    async fn next_seq(&self) -> Result<u64> {
        let archive = self.clone();
        tokio::task::spawn_blocking(move || {
            if !archive.directory.try_exists()? {
                return Ok(0);
            }
            archive.path(Key::Unit(0))?;
            let mut next = 0;
            for file in fs::read_dir(&archive.directory)? {
                let name = file?.file_name();
                if let Some(seq) = name.to_string_lossy().strip_prefix("unit-") {
                    next = next.max(u64::try_from(seq.parse::<i64>()?)? + 1);
                }
            }
            if next > 0 {
                archive.read_entry(Key::Unit(next - 1))?;
            }
            Ok(next)
        })
        .await?
    }

    /// Once dispatched, the finite filesystem write may finish after caller cancellation.
    async fn save(&self, entry: &Entry) -> Result<()> {
        let archive = self.clone();
        let entry = entry.clone();

        tokio::task::spawn_blocking(move || {
            fs::create_dir_all(&archive.directory)?;
            let path = archive.path(entry.key)?;
            archive.check_sources(&entry)?;

            let mut draft = tempfile::NamedTempFile::new_in(&archive.directory)?;
            serde_json::to_writer(
                &mut draft,
                &(address_of(&path)?, &entry.digest, &entry.source),
            )?;
            writeln!(draft)?;
            draft.write_all(entry.text().as_bytes())?;
            draft.as_file().sync_all()?;

            if let Err(err) = draft.persist_noclobber(&path) {
                if err.error.kind() != ErrorKind::AlreadyExists {
                    return Err(err.error.into());
                }

                entry.check_retry(&archive.read_entry(entry.key)?)?;
            }

            #[cfg(unix)]
            fs::File::open(&archive.directory)?.sync_all()?;
            Ok(())
        })
        .await?
    }

    async fn load(&self, key: Key) -> Result<Entry> {
        let archive = self.clone();

        tokio::task::spawn_blocking(move || {
            let entry = archive.read_entry(key)?;
            archive.check_sources(&entry)?;
            Ok(entry)
        })
        .await?
    }
}
