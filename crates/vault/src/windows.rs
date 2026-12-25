//! Windows has no std directory-relative open. Pin each ancestor without delete
//! sharing, checking the handle itself so junctions cannot substitute another tree.

use crate::{Error, Publish};
use std::{
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{self, Component, Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_READ, FILE_SHARE_WRITE,
};

pub(super) struct Directory {
    pub(super) path: PathBuf,
    handles: Vec<File>,
}

pub(super) fn create(path: &Path) -> io::Result<Directory> {
    if path.components().any(|part| part == Component::ParentDir) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Vault paths cannot traverse parents",
        ));
    }

    let mut dir = Directory {
        path: PathBuf::new(),
        handles: Vec::new(),
    };
    for part in path::absolute(path)?.components() {
        dir.path.push(part);

        if let Component::Normal(_) = part {
            dir.handles.push(pin(&dir.path)?);
        }
    }

    Ok(dir)
}

fn pin(path: &Path) -> io::Result<File> {
    match fs::create_dir(path) {
        Ok(()) => (),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
        Err(error) => return Err(error),
    }

    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let metadata = file.metadata()?;

    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected a plain Vault directory",
        ));
    }

    Ok(file)
}

pub(super) fn lock_journals(room: &Directory) -> Result<Directory, Error> {
    let path = room.path.join(".internal");
    let handle = pin(&path)?;
    let lock = open(&path.join("workers.lock"), true)?;
    lock.lock()?;

    Ok(Directory {
        path,
        handles: vec![handle, lock],
    })
}

fn open(path: &Path, create: bool) -> Result<File, Error> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .append(!create)
        .create(create)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let metadata = file.metadata()?;

    if !metadata.is_file()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || winapi_util::file::information(&file)?.number_of_links() != 1
    {
        return Err(Error::InvalidJournal);
    }

    Ok(file)
}

pub(super) fn journal(dir: &Directory, name: &str) -> Result<Option<File>, Error> {
    match open(&dir.path.join(name), false) {
        Ok(file) => Ok(Some(file)),
        Err(Error::Io(error)) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub(super) fn publish(
    dir: &Directory,
    name: &str,
    content: fmt::Arguments<'_>,
    mode: Publish,
) -> io::Result<()> {
    let mut draft = tempfile::NamedTempFile::new_in(&dir.path)?;
    draft.write_fmt(content)?;
    draft.as_file().sync_all()?;
    let path = dir.path.join(name);

    match mode {
        Publish::New => draft.persist_noclobber(path)?,
        Publish::Replace => draft.persist(path)?,
    };

    Ok(())
}
