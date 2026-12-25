//! One file-backed room. Only the Markdown notes belong to the searchable corpus.

#[cfg(unix)]
mod directory;
#[cfg(windows)]
#[path = "windows.rs"]
mod directory;

enum Publish {
    New,
    Replace,
}
mod journal;

use hearth::machines::{
    IllegalTransition, Transition,
    worker_lifecycle::{InstanceEvent, InstancePhase, SwarmEvent, SwarmState},
};
use hearth_ids::RoomKey;
use protocol::commands::runtime::WorkerStep;
use std::{io, path::Path, sync::Arc};
use uuid::Uuid;
pub use vault_index::{Search, search};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Vault I/O: {0}")]
    Io(#[from] io::Error),
    #[error("Vault search: {0}")]
    Index(#[source] vault_index::Error),
    #[error("A note needs a single safe title, nonempty text and room within the file limit")]
    InvalidNote,
    #[error("Worker has not bound a session")]
    UnknownWorker,
    #[error("Worker swarm already disposed")]
    Disposed,
    #[error("Invalid worker journal")]
    InvalidJournal,
    #[error("Worker journal JSON: {0}")]
    JournalJson(#[from] serde_json::Error),
    #[error(transparent)]
    Instance(#[from] IllegalTransition<InstancePhase, InstanceEvent>),
    #[error(transparent)]
    Swarm(#[from] IllegalTransition<SwarmState, SwarmEvent>),
}

#[derive(Clone)]
pub struct VaultHouse {
    directory: Arc<directory::Directory>,
    room: RoomKey,
}

impl VaultHouse {
    /// Open or create the room without following symlinks in the configured path.
    pub fn open(root: &Path, room: &RoomKey) -> Result<Self, Error> {
        let directory = directory::create(&root.join(room.as_str()))?;

        Ok(Self {
            directory: Arc::new(directory),
            room: room.clone(),
        })
    }

    pub fn recall(&self, query: &str, limit: usize) -> Result<Search, Error> {
        #[cfg(unix)]
        let result = vault_index::search_dir(&self.directory, query, limit);
        #[cfg(windows)]
        let result = search(&self.directory.path, query, limit);

        result.map_err(Error::Index)
    }

    /// Publish a fresh Markdown file; the return value is its room-relative path.
    pub fn remember(&self, title: &str, body: &str) -> Result<String, Error> {
        let title = title.trim();

        if matches!(title, "" | "." | "..")
            || title.contains(['/', '\\', '\0', '\n', '\r'])
            || body.trim().is_empty()
        {
            return Err(Error::InvalidNote);
        }
        if title.len() + body.len() + 4 > vault_index::MAX_FILE_BYTES {
            return Err(Error::InvalidNote);
        }

        let id = format!("{}.md", Uuid::new_v4());
        directory::publish(
            &self.directory,
            &id,
            format_args!("# {title}\n\n{body}"),
            Publish::New,
        )?;

        Ok(id)
    }

    /// Replay and advance one swarm under the room journal lock. Retirement disposes it.
    pub fn worker_step(
        &self,
        step: &WorkerStep,
    ) -> Result<(InstancePhase, Vec<Transition>), Error> {
        journal::advance(&self.directory, &self.room, step)
    }
}
