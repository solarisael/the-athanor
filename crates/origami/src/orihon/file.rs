use std::{
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

use anyhow::{Result, ensure};
use hearth_ids::RoomKey;

use super::{Entry, Key, sha256};
use crate::Archive;

/// An archive beneath a caller-owned, trusted root directory.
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
        Ok(self.directory.join(name))
    }
}

impl Archive for FileArchive {
    /// Once dispatched, the finite filesystem write may finish after caller cancellation.
    async fn save(&self, entry: &Entry) -> Result<()> {
        let path = self.path(entry.key())?;
        let directory = self.directory.clone();
        let entry = entry.clone();
        tokio::task::spawn_blocking(move || {
            std::fs::create_dir_all(&directory)?;
            let mut draft = tempfile::NamedTempFile::new_in(&directory)?;
            writeln!(draft, "{}", sha256(entry.text()))?;
            draft.write_all(entry.text().as_bytes())?;
            draft.as_file().sync_all()?;

            if let Err(err) = draft.persist_noclobber(&path) {
                ensure!(err.error.kind() == ErrorKind::AlreadyExists, err.error);
                let existing = decode(entry.key(), std::fs::read_to_string(&path)?)?;
                ensure!(
                    existing == entry,
                    "Orihon key already holds different content"
                );
            }
            #[cfg(unix)]
            std::fs::File::open(&directory)?.sync_all()?;
            Ok(())
        })
        .await?
    }

    async fn load(&self, key: Key) -> Result<Entry> {
        decode(key, tokio::fs::read_to_string(self.path(key)?).await?)
    }
}

fn decode(key: Key, mut content: String) -> Result<Entry> {
    let (digest, _) = content
        .split_once('\n')
        .ok_or_else(|| anyhow::anyhow!("missing Orihon digest"))?;
    let digest = digest.to_owned();
    content.drain(..=digest.len());
    Entry::verified(key, content, &digest)
}
