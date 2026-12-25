use super::{InteractiveChild, InteractiveCommand};
use rustix::process::{Pid, Signal, WaitOptions, kill_process, waitpid};
use std::{
    io,
    process::{Child as Process, Command, ExitStatus},
    sync::mpsc,
    thread,
};

pub(super) struct Child {
    process: Process,
    reaper: Option<mpsc::Sender<Pid>>,
}

impl Child {
    pub(super) fn id(&self) -> u32 {
        self.process.id()
    }
    pub(super) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.process.try_wait()
    }
    pub(super) fn wait(&mut self) -> io::Result<ExitStatus> {
        self.process.wait()
    }
    pub(super) fn terminate(&mut self) -> io::Result<()> {
        self.process.kill()
    }

    pub(super) fn request_stop(&self) -> io::Result<()> {
        // The caller checked try_wait; nobody else can reap this direct child.
        Ok(kill_process(Pid::from_child(&self.process), Signal::TERM)?)
    }

    pub(super) fn release_on_drop(&mut self) -> io::Result<()> {
        if self.reaper.is_some() {
            return Ok(());
        }

        // Reserve the waiter now: a thread allocation failure must not surrender ownership.
        let (send, recv) = mpsc::channel();
        thread::Builder::new()
            .name("released-child".into())
            .spawn(move || {
                if let Ok(pid) = recv.recv()
                    && let Err(error) =
                        rustix::io::retry_on_intr(|| waitpid(Some(pid), WaitOptions::empty()))
                {
                    eprintln!("cannot reap released child {pid}: {error}");
                }
            })?;
        self.reaper = Some(send);

        Ok(())
    }

    fn finish_ownership(&mut self) -> io::Result<()> {
        if self.try_wait()?.is_some() {
            return Ok(());
        }
        if let Some(reaper) = &self.reaper {
            return reaper
                .send(Pid::from_child(&self.process))
                .map_err(io::Error::other);
        }

        self.terminate()?;
        self.wait()?;

        Ok(())
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        if let Err(error) = self.finish_ownership() {
            eprintln!("cannot finish child {}: {error}", self.id());
        }
    }
}

pub(super) fn spawn(spec: &InteractiveCommand, _new_console: bool) -> io::Result<InteractiveChild> {
    let command = &spec.command;
    let mut native = Command::new(command.get_program());
    native.args(command.get_args());

    if let Some(dir) = command.get_current_dir() {
        native.current_dir(dir);
    }
    if command.get_envs().next().is_some() {
        native.env_clear().envs(
            command
                .get_envs()
                .filter_map(|(key, value)| value.map(|value| (key, value))),
        );
    }

    let process = native.spawn()?;
    Ok(InteractiveChild {
        inner: Child {
            process,
            reaper: None,
        },
    })
}
