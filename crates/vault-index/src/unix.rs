use rustix::fs::{AtFlags, FileType, Mode, OFlags, openat, statat};
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::{Error, ErrorKind, Result},
    os::unix::ffi::OsStrExt,
    path::Path,
};

pub(super) type Dir = File;

pub(super) fn root(path: &Path) -> Result<Dir> {
    let mut dir = File::open(".")?;
    for component in path.components() {
        let name = component.as_os_str();
        let kind = statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW)?;

        if FileType::from_raw_mode(kind.st_mode).is_symlink() {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "Vault root: refused symbolic link",
            ));
        }
        dir = child(&dir, Path::new(name))?;
    }
    Ok(dir)
}

pub(super) fn child(parent: &Dir, name: &Path) -> Result<Dir> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    Ok(openat(parent, name, flags, Mode::empty())?.into())
}

pub(super) fn file(parent: &Dir, name: &Path) -> Result<File> {
    let flags =
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NOCTTY;
    let file = File::from(openat(parent, name, flags, Mode::empty())?);

    if rustix::fs::fstat(&file)?.st_nlink != 1 {
        return Err(Error::other("refused shared file"));
    }
    Ok(file)
}

pub(super) fn entries(dir: &Dir) -> Result<Vec<(OsString, FileType)>> {
    let mut names = Vec::new();
    for entry in rustix::fs::Dir::read_from(dir)? {
        let entry = entry?;
        let name = OsStr::from_bytes(entry.file_name().to_bytes());

        if name == "." || name == ".." {
            continue;
        }

        // A concurrent remember can rename a temporary note after enumeration.
        let info = match statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(info) => info,
            Err(rustix::io::Errno::NOENT) => continue,
            Err(error) => return Err(error.into()),
        };
        names.push((name.to_owned(), FileType::from_raw_mode(info.st_mode)));
    }
    Ok(names)
}
