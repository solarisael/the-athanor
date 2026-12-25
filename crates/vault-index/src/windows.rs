use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{Error, ErrorKind, Result},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

const REPARSE_POINT: u32 = 0x400;
const OPEN_REPARSE_POINT: u32 = 0x00200000;
const BACKUP_SEMANTICS: u32 = 0x02000000;

// Without DELETE sharing, each ancestor stays pinned until descendants close.
pub(super) struct Dir {
    path: PathBuf,
    _pins: Vec<File>,
}

fn open(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(1 | 2)
        .custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS)
        .open(path)?;

    if file.metadata()?.file_attributes() & REPARSE_POINT != 0 {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "refused symbolic link or reparse point",
        ));
    }
    Ok(file)
}

pub(super) fn root(path: &Path) -> Result<Dir> {
    let path = std::path::absolute(path)?;
    let mut pins = Vec::new();
    let mut prefix = PathBuf::new();
    for part in path.components() {
        prefix.push(part);
        if prefix.is_absolute() {
            pins.push(open(&prefix)?);
        }
    }
    Ok(Dir { path, _pins: pins })
}

pub(super) fn child(dir: &Dir, name: &Path) -> Result<Dir> {
    let path = dir.path.join(name);
    let pin = open(&path)?;
    Ok(Dir {
        path,
        _pins: vec![pin],
    })
}

pub(super) fn file(dir: &Dir, name: &Path) -> Result<File> {
    let file = open(&dir.path.join(name))?;

    if winapi_util::file::information(&file)?.number_of_links() != 1 {
        return Err(Error::other("refused shared file"));
    }

    Ok(file)
}

pub(super) fn entries(dir: &Dir) -> Result<Vec<(OsString, fs::FileType)>> {
    let mut entries = Vec::new();
    for item in fs::read_dir(&dir.path)? {
        let item = item?;
        entries.push((item.file_name(), item.file_type()?));
    }
    Ok(entries)
}
