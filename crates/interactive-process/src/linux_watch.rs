use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    process::{Pid, PidfdFlags, pidfd_open},
};
use std::{fs, io, os::fd::OwnedFd, path::PathBuf};

pub(super) struct Watch {
    process_id: u32,
    handle: OwnedFd,
}

impl Watch {
    pub(super) fn open(process_id: u32) -> io::Result<Self> {
        let pid = i32::try_from(process_id)
            .ok()
            .and_then(Pid::from_raw)
            .ok_or(io::ErrorKind::InvalidInput)?;
        Ok(Self {
            process_id,
            handle: pidfd_open(pid, PidfdFlags::empty())?,
        })
    }

    pub(super) fn process_id(&self) -> u32 {
        self.process_id
    }

    pub(super) fn has_exited(&self) -> io::Result<bool> {
        let mut fds = [PollFd::new(&self.handle, PollFlags::IN)];
        Ok(poll(&mut fds, Some(&Timespec::default()))? != 0)
    }

    pub(super) fn image_path(&self) -> io::Result<PathBuf> {
        let path = fs::read_link(format!("/proc/{}/exe", self.process_id))?;

        // If the number was recycled before read_link, discard the replacement's image.
        if self.has_exited()? {
            return Err(io::ErrorKind::NotFound.into());
        }

        Ok(path)
    }
}
