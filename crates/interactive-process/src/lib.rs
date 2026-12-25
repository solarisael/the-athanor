use std::{
    ffi::OsStr,
    io,
    path::Path,
    process::{Command, ExitStatus},
    time::{Duration, Instant},
};

/// Starts one direct child in its own interactive console on Windows.
/// With no environment edits, the OS inherits the parent's environment. With
/// any edits, only supplied entries are passed; supply the base at the CLI edge.
pub struct InteractiveCommand {
    command: Command,
}

impl InteractiveCommand {
    pub fn new(program: impl AsRef<OsStr>) -> Self {
        Self {
            command: Command::new(program),
        }
    }

    pub fn arg(&mut self, argument: impl AsRef<OsStr>) -> &mut Self {
        self.command.arg(argument);
        self
    }

    pub fn args<I, S>(&mut self, arguments: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.command.args(arguments);
        self
    }

    pub fn current_dir(&mut self, directory: impl AsRef<Path>) -> &mut Self {
        self.command.current_dir(directory);
        self
    }

    pub fn env(&mut self, key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> &mut Self {
        self.command.env(key, value);
        self
    }

    pub fn env_remove(&mut self, key: impl AsRef<OsStr>) -> &mut Self {
        self.command.env_remove(key);
        self
    }

    pub fn spawn(&self) -> io::Result<InteractiveChild> {
        platform::spawn(self, true)
    }
}

/// Owns a direct child without requesting a new console; on Windows the job owns its descendants too.
pub struct JobOwnedCommand {
    command: InteractiveCommand,
}

impl JobOwnedCommand {
    pub fn new(program: impl AsRef<OsStr>) -> Self {
        Self {
            command: InteractiveCommand::new(program),
        }
    }

    pub fn arg(&mut self, argument: impl AsRef<OsStr>) -> &mut Self {
        self.command.arg(argument);
        self
    }

    pub fn args<I, S>(&mut self, arguments: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.command.args(arguments);
        self
    }

    pub fn current_dir(&mut self, directory: impl AsRef<Path>) -> &mut Self {
        self.command.current_dir(directory);
        self
    }

    pub fn env(&mut self, key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> &mut Self {
        self.command.env(key, value);
        self
    }

    pub fn env_remove(&mut self, key: impl AsRef<OsStr>) -> &mut Self {
        self.command.env_remove(key);
        self
    }

    pub fn spawn(&self) -> io::Result<InteractiveChild> {
        platform::spawn(&self.command, false)
    }
}

/// Dropping kills the owned child (the job tree on Windows), unless released.
pub struct InteractiveChild {
    inner: platform::Child,
}

impl InteractiveChild {
    pub fn id(&self) -> u32 {
        self.inner.id()
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.inner.try_wait()
    }

    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        self.inner.wait()
    }

    pub fn terminate(&mut self) -> io::Result<()> {
        self.inner.terminate()
    }

    /// Allow the child to finish shutdown before forcing termination and waiting.
    /// Sends TERM on Unix. A Windows console shutdown request must originate
    /// in the child's console; there the grace period lets an existing request finish.
    pub fn stop(&mut self, grace: Duration) -> io::Result<ExitStatus> {
        if let Some(status) = self.try_wait()? {
            return Ok(status);
        }
        #[cfg(unix)]
        self.inner.request_stop()?;

        let start = Instant::now();
        while start.elapsed() < grace {
            if let Some(status) = self.try_wait()? {
                return Ok(status);
            }
            std::thread::sleep(
                grace
                    .saturating_sub(start.elapsed())
                    .min(Duration::from_millis(10)),
            );
        }
        self.terminate()?;
        self.wait()
    }

    /// Leave the child running on drop. On failure the caller still owns it.
    pub fn release_on_drop(&mut self) -> io::Result<()> {
        self.inner.release_on_drop()
    }
}

#[cfg(windows)]
mod platform {
    use super::{InteractiveChild, InteractiveCommand};
    use std::{
        ffi::{OsStr, c_void},
        io,
        mem::size_of,
        os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
            process::ExitStatusExt,
        },
        process::ExitStatus,
        ptr::null,
    };
    use windows_sys::Win32::{
        Foundation::{WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::{
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject,
            },
            Threading::{
                CREATE_NEW_CONSOLE, CREATE_NEW_PROCESS_GROUP, CREATE_SUSPENDED,
                CREATE_UNICODE_ENVIRONMENT, CreateProcessW, GetExitCodeProcess, INFINITE,
                PROCESS_INFORMATION, ResumeThread, STARTUPINFOW, TerminateProcess,
                WaitForSingleObject,
            },
        },
    };

    const BACKSLASH: u16 = b'\\' as u16;
    const DOUBLE_QUOTE: u16 = b'"' as u16;
    const EQUALS: u16 = b'=' as u16;
    const SPACE: u16 = b' ' as u16;
    const TAB: u16 = b'\t' as u16;
    const TERMINATED_EXIT_CODE: u32 = 1;

    pub(super) struct Child {
        _job: OwnedHandle,
        handle: OwnedHandle,
        pid: u32,
        status: Option<ExitStatus>,
    }

    impl Child {
        pub(super) fn id(&self) -> u32 {
            self.pid
        }

        pub(super) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
            if let Some(status) = self.status {
                return Ok(Some(status));
            }
            match unsafe { WaitForSingleObject(self.handle.as_raw_handle(), 0) } {
                WAIT_TIMEOUT => Ok(None),
                WAIT_OBJECT_0 => self.read_exit_status().map(Some),
                WAIT_FAILED => Err(io::Error::last_os_error()),
                result => Err(io::Error::other(format!(
                    "unexpected process wait result {result}"
                ))),
            }
        }

        pub(super) fn wait(&mut self) -> io::Result<ExitStatus> {
            if let Some(status) = self.status {
                return Ok(status);
            }
            match unsafe { WaitForSingleObject(self.handle.as_raw_handle(), INFINITE) } {
                WAIT_OBJECT_0 => self.read_exit_status(),
                WAIT_FAILED => Err(io::Error::last_os_error()),
                result => Err(io::Error::other(format!(
                    "unexpected process wait result {result}"
                ))),
            }
        }

        pub(super) fn terminate(&mut self) -> io::Result<()> {
            if self.try_wait()?.is_some() {
                return Ok(());
            }
            if unsafe { TerminateProcess(self.handle.as_raw_handle(), TERMINATED_EXIT_CODE) } != 0 {
                return Ok(());
            }

            let error = io::Error::last_os_error();

            if self.try_wait()?.is_some() {
                Ok(())
            } else {
                Err(error)
            }
        }

        fn read_exit_status(&mut self) -> io::Result<ExitStatus> {
            let mut code = 0;
            if unsafe { GetExitCodeProcess(self.handle.as_raw_handle(), &mut code) } == 0 {
                return Err(io::Error::last_os_error());
            }
            let status = ExitStatus::from_raw(code);
            self.status = Some(status);
            Ok(status)
        }

        pub(super) fn release_on_drop(&mut self) -> io::Result<()> {
            let limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            let configured = unsafe {
                SetInformationJobObject(
                    self._job.as_raw_handle(),
                    JobObjectExtendedLimitInformation,
                    (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast::<c_void>(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            };
            if configured == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }

    fn create_kill_on_close_job() -> io::Result<OwnedHandle> {
        let raw_job = unsafe { CreateJobObjectW(null(), null()) };
        if raw_job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = unsafe { OwnedHandle::from_raw_handle(raw_job) };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let configured = unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast::<c_void>(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if configured == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    fn terminate_and_reap_suspended(process: &OwnedHandle) {
        unsafe {
            let _ = TerminateProcess(process.as_raw_handle(), TERMINATED_EXIT_CODE);
            let _ = WaitForSingleObject(process.as_raw_handle(), INFINITE);
        }
    }

    pub(super) fn spawn(
        command: &InteractiveCommand,
        create_new_console: bool,
    ) -> io::Result<InteractiveChild> {
        let command = &command.command;
        let application = application_name(command.get_program())?;
        let mut command_line = command_line(command)?;
        let environment = environment_block(command)?;
        let current_dir = command
            .get_current_dir()
            .map(|directory| nul_terminated(directory.as_os_str(), "current directory"))
            .transpose()?;
        let current_dir_pointer = current_dir
            .as_ref()
            .map_or(null(), |directory| directory.as_ptr());
        let job = create_kill_on_close_job()?;
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        let mut process = PROCESS_INFORMATION::default();
        let creation_flags = CREATE_NEW_PROCESS_GROUP
            | CREATE_SUSPENDED
            | CREATE_UNICODE_ENVIRONMENT
            | if create_new_console {
                CREATE_NEW_CONSOLE
            } else {
                0
            };
        let created = unsafe {
            CreateProcessW(
                application.as_ref().map_or(null(), |name| name.as_ptr()),
                command_line.as_mut_ptr(),
                null(),
                null(),
                0,
                creation_flags,
                environment
                    .as_ref()
                    .map_or(null(), |block| block.as_ptr().cast()),
                current_dir_pointer,
                &startup,
                &mut process,
            )
        };
        if created == 0 {
            return Err(io::Error::last_os_error());
        }
        let process_handle = unsafe { OwnedHandle::from_raw_handle(process.hProcess) };
        let thread_handle = unsafe { OwnedHandle::from_raw_handle(process.hThread) };

        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), process_handle.as_raw_handle()) }
            == 0
        {
            let error = io::Error::last_os_error();
            terminate_and_reap_suspended(&process_handle);
            return Err(error);
        }
        if unsafe { ResumeThread(thread_handle.as_raw_handle()) } == u32::MAX {
            let error = io::Error::last_os_error();
            terminate_and_reap_suspended(&process_handle);
            return Err(error);
        }
        drop(thread_handle);

        Ok(InteractiveChild {
            inner: Child {
                _job: job,
                handle: process_handle,
                pid: process.dwProcessId,
                status: None,
            },
        })
    }

    fn application_name(program: &OsStr) -> io::Result<Option<Vec<u16>>> {
        let bytes = program.as_encoded_bytes();

        if bytes.is_empty() || bytes.contains(&b'"') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid program",
            ));
        }

        // Only a null application name enables Windows' native PATH and
        // .exe search. Keep explicit paths pinned, including drive-relative ones.
        if !bytes.iter().any(|b| matches!(b, b'/' | b'\\' | b':')) {
            return Ok(None);
        }

        let mut path = std::path::PathBuf::from(program);
        if path.extension().is_none() {
            path.set_extension("exe");
        }

        nul_terminated(path.as_os_str(), "program").map(Some)
    }

    fn command_line(command: &std::process::Command) -> io::Result<Vec<u16>> {
        let mut line = Vec::new();
        append_quoted(&mut line, &wide(command.get_program(), "program")?);
        for argument in command.get_args() {
            line.push(SPACE);
            append_quoted(&mut line, &wide(argument, "argument")?);
        }
        line.push(0);
        Ok(line)
    }

    fn append_quoted(line: &mut Vec<u16>, argument: &[u16]) {
        let quote = argument.is_empty()
            || argument
                .iter()
                .any(|unit| matches!(*unit, SPACE | TAB | DOUBLE_QUOTE));
        if !quote {
            line.extend_from_slice(argument);
            return;
        }

        line.push(DOUBLE_QUOTE);
        let mut backslashes = 0;
        for &unit in argument {
            if unit == BACKSLASH {
                backslashes += 1;
                continue;
            }
            if unit == DOUBLE_QUOTE {
                line.extend(std::iter::repeat_n(BACKSLASH, backslashes * 2 + 1));
            } else {
                line.extend(std::iter::repeat_n(BACKSLASH, backslashes));
            }
            backslashes = 0;
            line.push(unit);
        }
        line.extend(std::iter::repeat_n(BACKSLASH, backslashes * 2));
        line.push(DOUBLE_QUOTE);
    }

    fn environment_block(command: &std::process::Command) -> io::Result<Option<Vec<u16>>> {
        if command.get_envs().next().is_none() {
            return Ok(None);
        }

        // Command keeps Windows keys in case-insensitive ordinal order and
        // resolves repeated overrides. Its getter only visits explicit edits.
        let mut block = Vec::new();
        for (key, value) in command.get_envs() {
            let units = wide(key, "environment key")?;

            // cmd.exe includes hidden entries such as =C:=C:\work.
            if units.is_empty() || units == [EQUALS] || units[1..].contains(&EQUALS) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid environment key",
                ));
            }
            if let Some(value) = value {
                block.extend(units);
                block.push(EQUALS);
                block.extend(nul_terminated(value, "environment value")?);
            }
        }
        if block.is_empty() {
            block.push(0);
        }
        block.push(0);
        Ok(Some(block))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn hidden_keys_preserve_the_initial_equals_only() -> io::Result<()> {
            for key in ["=C:", "=D:", "=ExitCode", "=::"] {
                let mut command = std::process::Command::new("cmd");
                command.env(key, "a=b");
                let expected: Vec<_> = format!("{key}=a=b\0\0").encode_utf16().collect();
                assert_eq!(environment_block(&command)?, Some(expected));
            }

            for key in ["", "=", "FOO=BAR", "=C:=", "x\0y"] {
                let mut command = std::process::Command::new("cmd");
                command.env(key, "value");
                assert!(
                    matches!(environment_block(&command), Err(e) if e.kind() == io::ErrorKind::InvalidInput)
                );
            }

            Ok(())
        }

        #[test]
        fn launches_bare_and_explicit_extensionless_commands() -> io::Result<()> {
            let system = std::env::var_os("SystemRoot").ok_or(io::ErrorKind::NotFound)?;
            let explicit = std::path::Path::new(&system).join("System32").join("cmd");

            for program in [OsStr::new("cmd"), explicit.as_os_str()] {
                let mut child = super::super::JobOwnedCommand::new(program)
                    .env("SystemRoot", &system)
                    .env("=ExitCode", "0")
                    .args(["/d", "/c", "exit", "37"])
                    .spawn()?;
                assert_eq!(child.wait()?.code(), Some(37));
            }

            Ok(())
        }
    }

    fn nul_terminated(value: &OsStr, field: &str) -> io::Result<Vec<u16>> {
        let mut units = wide(value, field)?;
        units.push(0);
        Ok(units)
    }

    fn wide(value: &OsStr, field: &str) -> io::Result<Vec<u16>> {
        let units: Vec<u16> = value.encode_wide().collect();
        if units.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{field} contains a NUL code unit"),
            ));
        }
        Ok(units)
    }
}

#[cfg(unix)]
#[path = "unix.rs"]
mod platform;

/// Observes one existing process by id without owning it.
///
/// On Windows the handle is opened once, so a later process that reuses the
/// id is never mistaken for the watched one. The watch never terminates.
pub struct ProcessWatch {
    inner: watch::Watch,
}

impl ProcessWatch {
    pub fn open(process_id: u32) -> io::Result<Self> {
        watch::Watch::open(process_id).map(|inner| Self { inner })
    }

    pub fn process_id(&self) -> u32 {
        self.inner.process_id()
    }

    /// `true` once the watched process has exited.
    pub fn has_exited(&self) -> io::Result<bool> {
        self.inner.has_exited()
    }

    /// The executable image of the watched process, read through the held
    /// handle, so a reused process id can never answer for it.
    pub fn image_path(&self) -> io::Result<std::path::PathBuf> {
        self.inner.image_path()
    }
}

#[cfg(windows)]
mod watch {
    use std::{
        io,
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    };
    use windows_sys::Win32::{
        Foundation::{WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            QueryFullProcessImageNameW, WaitForSingleObject,
        },
    };

    pub(super) struct Watch {
        process_id: u32,
        handle: OwnedHandle,
    }

    impl Watch {
        pub(super) fn open(process_id: u32) -> io::Result<Self> {
            // SAFETY: OpenProcess has no pointer arguments; a null answer is an error.
            let raw = unsafe {
                OpenProcess(
                    PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                    0,
                    process_id,
                )
            };
            if raw.is_null() {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: raw is a fresh process handle this value now owns.
            let handle = unsafe { OwnedHandle::from_raw_handle(raw as _) };
            Ok(Self { process_id, handle })
        }

        pub(super) fn process_id(&self) -> u32 {
            self.process_id
        }

        pub(super) fn has_exited(&self) -> io::Result<bool> {
            // SAFETY: the owned handle stays open for the duration of the call.
            match unsafe { WaitForSingleObject(self.handle.as_raw_handle() as _, 0) } {
                WAIT_OBJECT_0 => Ok(true),
                WAIT_TIMEOUT => Ok(false),
                WAIT_FAILED => Err(io::Error::last_os_error()),
                other => Err(io::Error::other(format!(
                    "unexpected process wait result {other}"
                ))),
            }
        }

        pub(super) fn image_path(&self) -> io::Result<std::path::PathBuf> {
            use std::os::windows::ffi::OsStringExt;
            let mut buffer = vec![0u16; 32_768];
            let mut size = buffer.len() as u32;
            // SAFETY: the buffer outlives the call and size names its capacity;
            // flag 0 is PROCESS_NAME_WIN32.
            let ok = unsafe {
                QueryFullProcessImageNameW(
                    self.handle.as_raw_handle() as _,
                    0,
                    buffer.as_mut_ptr(),
                    &mut size,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            buffer.truncate(size as usize);
            Ok(std::ffi::OsString::from_wide(&buffer).into())
        }
    }
}

#[cfg(target_os = "linux")]
#[path = "linux_watch.rs"]
mod watch;

#[cfg(all(unix, not(target_os = "linux")))]
mod watch {
    use std::{io, path::PathBuf};
    pub(super) enum Watch {}
    impl Watch {
        pub(super) fn open(_: u32) -> io::Result<Self> {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "native process watch needs Linux or Windows",
            ))
        }
        pub(super) fn process_id(&self) -> u32 {
            match *self {}
        }
        pub(super) fn has_exited(&self) -> io::Result<bool> {
            match *self {}
        }
        pub(super) fn image_path(&self) -> io::Result<PathBuf> {
            match *self {}
        }
    }
}
