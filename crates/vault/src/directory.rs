//! Resolve each component once. A renamed room must not redirect a pending operation.

use crate::{Error, Publish};
use rustix::{
    fs::{AtFlags, Mode, OFlags, mkdirat, openat, renameat, unlinkat},
    io::Errno,
};
use std::{
    ffi::OsStr,
    fmt,
    fs::File,
    io::{self, Write},
    os::unix::fs::MetadataExt,
    path::{Component, Path},
};
use uuid::Uuid;

pub(super) type Directory = File;

pub(super) fn create(path: &Path) -> io::Result<Directory> {
    if path.components().any(|part| part == Component::ParentDir) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Vault paths cannot traverse parents",
        ));
    }

    let mut parent = File::open(if path.is_absolute() { "/" } else { "." })?;

    for part in path.components() {
        if let Component::Normal(name) = part {
            parent = child(&parent, name)?;
        }
    }

    Ok(parent)
}

fn child(parent: &File, name: &OsStr) -> io::Result<File> {
    let flags = OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW;

    match mkdirat(parent, name, Mode::RWXU) {
        Ok(()) => parent.sync_all()?,
        Err(Errno::EXIST) => (),
        Err(error) => return Err(error.into()),
    }

    Ok(openat(parent, name, flags, Mode::empty())?.into())
}

pub(super) fn lock_journals(room: &Directory) -> io::Result<Directory> {
    let journals = child(room, OsStr::new(".internal"))?;
    journals.lock()?;

    Ok(journals)
}

pub(super) fn journal(journals: &Directory, name: &str) -> Result<Option<File>, Error> {
    let flags = OFlags::RDWR
        | OFlags::APPEND
        | OFlags::CLOEXEC
        | OFlags::NOFOLLOW
        | OFlags::NONBLOCK
        | OFlags::NOCTTY;
    let file = match openat(journals, name, flags, Mode::empty()) {
        Ok(fd) => File::from(fd),
        Err(Errno::NOENT) => return Ok(None),
        Err(error) => return Err(io::Error::from(error).into()),
    };
    let metadata = file.metadata()?;

    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(Error::InvalidJournal);
    }

    Ok(Some(file))
}

/// A draft has no searchable extension. Publish only complete, synced bytes.
pub(super) fn publish(
    dir: &Directory,
    name: &str,
    content: fmt::Arguments<'_>,
    mode: Publish,
) -> io::Result<()> {
    let temp = format!(".{}.tmp", Uuid::new_v4());
    let create = OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::WRONLY;
    let mut file = File::from(openat(dir, &temp, create, Mode::RUSR | Mode::WUSR)?);
    let result = file
        .write_fmt(content)
        .and_then(|()| file.sync_all())
        .and_then(|()| commit(dir, &temp, name, mode));

    if let Err(error) = result {
        unlinkat(dir, &temp, AtFlags::empty())?;
        return Err(error);
    }

    dir.sync_all()
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn commit(dir: &Directory, temp: &str, name: &str, mode: Publish) -> io::Result<()> {
    use rustix::fs::{RenameFlags, renameat_with};
    match mode {
        Publish::New => renameat_with(dir, temp, dir, name, RenameFlags::NOREPLACE)?,
        Publish::Replace => renameat(dir, temp, dir, name)?,
    }

    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn commit(dir: &Directory, temp: &str, name: &str, mode: Publish) -> io::Result<()> {
    match mode {
        Publish::New => {
            rustix::fs::linkat(dir, temp, dir, name, AtFlags::empty())?;
            unlinkat(dir, temp, AtFlags::empty())?;
        }
        Publish::Replace => renameat(dir, temp, dir, name)?,
    }

    Ok(())
}
