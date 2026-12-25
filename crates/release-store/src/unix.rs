use std::{
    fs::{self, File, OpenOptions},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

use anyhow::{Result, ensure};
use rustix::{
    fs::{Mode, OFlags, RenameFlags, mkdirat, openat, renameat_with},
    io::Errno,
};
use tempfile::NamedTempFile;

pub(crate) struct Dir(File);

impl Dir {
    pub(crate) fn open(path: &Path, create: bool) -> Result<Self> {
        let mut dir = File::open(if path.is_absolute() { "/" } else { "." })?;
        let flags = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY;

        for part in path {
            dir = match openat(&dir, part, flags, Mode::empty()) {
                Err(Errno::NOENT) if create => {
                    match mkdirat(&dir, part, Mode::RWXU) {
                        Ok(()) | Err(Errno::EXIST) => dir.sync_all()?,
                        Err(error) => return Err(error.into()),
                    }
                    openat(&dir, part, flags, Mode::empty())?.into()
                }
                other => other?.into(),
            };
        }

        Ok(Self(dir))
    }

    // Keep tempfile's path-based create, persist and cleanup on the opened directory,
    // even if a writable ancestor is renamed while an operation is in progress.
    pub(crate) fn path(&self) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.0.as_raw_fd()))
    }

    pub(crate) fn replace(&self, temp: NamedTempFile, path: &Path) -> Result<()> {
        temp.persist(path)?;
        self.sync()
    }

    pub(crate) fn remove(&self, path: &Path) -> Result<()> {
        fs::remove_file(path)?;
        self.sync()
    }

    pub(crate) fn publish(&self, from: &Path, to: &Path) -> Result<()> {
        renameat_with(&self.0, from, &self.0, to, RenameFlags::NOREPLACE)?;
        self.sync()
    }

    pub(crate) fn sync(&self) -> Result<()> {
        self.0.sync_all()?;
        Ok(())
    }
}

pub(crate) fn open_file(path: &Path, lock: bool) -> Result<File> {
    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY;
    let file = OpenOptions::new()
        .read(true)
        .write(lock)
        .create(lock)
        .mode(0o600)
        .custom_flags(flags.bits() as i32)
        .open(path)?;
    let meta = file.metadata()?;

    ensure!(
        meta.is_file() && meta.nlink() == 1,
        "expected an unshared regular file"
    );

    Ok(file)
}
