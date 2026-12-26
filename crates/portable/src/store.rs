use super::ledger::{Change, Ledger, full};
#[cfg(unix)]
use super::uncertain;
use hearth_ids::RoomKey;
use protocol::{Failure, FailureClass};
use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};
use tempfile::NamedTempFile;

const MAX_BYTES: usize = 8 * 1024 * 1024;

pub(super) struct Store {
    room: RoomKey,
    directory: PathBuf,
    path: PathBuf,
}

impl Store {
    pub fn open(root: &Path, room: &RoomKey) -> Result<Self, Failure> {
        let directory = root.join(room.as_str());
        fs::create_dir_all(&directory).map_err(storage)?;
        let store = Self {
            room: room.clone(),
            path: directory.join("sessions.ledger"),
            directory,
        };
        let _lock = store.lock()?;

        match store.load() {
            Ok(mut ledger) => {
                if ledger.expire(SystemTime::now()) {
                    store.save(&ledger)?;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                store.save(&Ledger::new(room.clone()))?;
            }
            Err(error) => return Err(storage(error)),
        }

        Ok(store)
    }

    // The lock must outlive replacement of the ledger inode. Independent opens
    // (e.g. retiring and reopening a room) share this same serialization point.
    fn lock(&self) -> Result<File, Failure> {
        let path = self.directory.join("sessions.lock");

        if !self.directory.symlink_metadata().map_err(storage)?.is_dir() || path.is_symlink() {
            return Err(storage(io::ErrorKind::InvalidInput.into()));
        }

        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(storage)?;
        lock.lock().map_err(storage)?;

        Ok(lock)
    }

    pub fn transact<T>(
        &self,
        operation: impl FnOnce(&mut Ledger) -> Result<Change<T>, Failure>,
    ) -> Result<T, Failure> {
        let _lock = self.lock()?;
        let mut ledger = self.load().map_err(storage)?;

        if ledger.expire(SystemTime::now()) {
            // Retire even when the incoming request itself is refused.
            self.save(&ledger)?;
        }

        match operation(&mut ledger)? {
            Change::Read(reply) => Ok(reply),
            Change::Commit(reply) => {
                self.save(&ledger)?;
                Ok(reply)
            }
        }
    }

    fn load(&self) -> io::Result<Ledger> {
        let metadata = self.path.symlink_metadata()?;

        if !metadata.is_file() || metadata.len() > MAX_BYTES as u64 {
            return Err(io::ErrorKind::InvalidData.into());
        }

        let ledger: Ledger = serde_json::from_slice(&fs::read(&self.path)?)?;

        if !ledger.valid_for(&self.room) {
            return Err(io::ErrorKind::InvalidData.into());
        }

        Ok(ledger)
    }

    fn save(&self, ledger: &Ledger) -> Result<(), Failure> {
        let bytes = serde_json::to_vec(ledger).map_err(|error| storage(error.into()))?;

        if bytes.len() > MAX_BYTES {
            return Err(full());
        }

        let mut file = NamedTempFile::new_in(&self.directory).map_err(storage)?;
        file.write_all(&bytes).map_err(storage)?;
        file.as_file().sync_all().map_err(storage)?;
        file.persist(&self.path)
            .map_err(|error| storage(error.error))?;

        #[cfg(unix)]
        File::open(&self.directory)
            .and_then(|dir| dir.sync_all())
            .map_err(|_| uncertain())?;

        Ok(())
    }
}

fn storage(error: io::Error) -> Failure {
    Failure::new(
        FailureClass::Unavailable,
        "session_storage",
        "portable",
        format!("Session ledger unavailable: {}", error.kind()),
    )
}
