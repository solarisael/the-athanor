use std::{
    fs::{self, File, OpenOptions},
    io::{Error, ErrorKind},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};

use anyhow::{Result, ensure};
use tempfile::NamedTempFile;
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileInformationByHandle,
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};

pub(crate) struct Dir {
    path: PathBuf,
    // Deny delete sharing on the entire chain so a parent can't be swapped for a junction.
    _ancestors: Vec<File>,
}

impl Dir {
    pub(crate) fn open(path: &Path, create: bool) -> Result<Self> {
        let path = std::path::absolute(path)?;
        let mut handles = Vec::new();
        let mut options = OpenOptions::new();
        options
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS);

        for part in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
            let handle = match options.open(part) {
                Err(e) if create && e.kind() == ErrorKind::NotFound => {
                    fs::create_dir(part)?;
                    options.open(part)?
                }
                other => other?,
            };
            let meta = handle.metadata()?;

            ensure!(
                meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
                "refused reparse point or non-directory"
            );

            handles.push(handle);
        }

        Ok(Self {
            path,
            _ancestors: handles,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn replace(&self, temp: NamedTempFile, dest: &Path) -> Result<()> {
        let path = temp.into_temp_path();
        move_file(&path, dest, MOVEFILE_REPLACE_EXISTING)
    }

    pub(crate) fn remove(&self, path: &Path) -> Result<()> {
        // Removal from the active namespace must be write-through too.
        let retired = NamedTempFile::new_in(self.path())?.into_temp_path();
        move_file(path, &retired, MOVEFILE_REPLACE_EXISTING)?;
        retired.close()?;
        Ok(())
    }

    pub(crate) fn publish(&self, from: &Path, to: &Path) -> Result<()> {
        move_file(from, to, 0)
    }
}

pub(crate) fn open_file(path: &Path, lock: bool) -> Result<File> {
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(lock)
        .create(lock)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);

    if lock {
        options.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE);
    }

    let file = options.open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();

    // SAFETY: file owns the live handle and info is writable for the duration of the call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(Error::last_os_error().into());
    }
    ensure!(
        file.metadata()?.is_file()
            && info.nNumberOfLinks == 1
            && info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "expected an unshared regular file"
    );

    Ok(file)
}

fn move_file(from: &Path, to: &Path, flags: u32) -> Result<()> {
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let source = wide(from);
    let dest = wide(to);

    // SAFETY: both validated, NUL-terminated UTF-16 buffers outlive the synchronous call.
    if unsafe {
        MoveFileExW(
            source.as_ptr(),
            dest.as_ptr(),
            flags | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        // A reader may veto replacement on Windows. Keep both the current
        // pointer and the pending journal intact; never unlink to force a flip.
        return Err(Error::last_os_error().into());
    }

    Ok(())
}
