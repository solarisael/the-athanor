#![cfg(any(target_os = "linux", windows))]
use interactive_process::{JobOwnedCommand, ProcessWatch};
use std::{
    fs, io,
    path::Path,
    thread,
    time::{Duration, Instant},
};

fn until(mut ready: impl FnMut() -> io::Result<bool>) -> io::Result<()> {
    let start = Instant::now();
    while !ready()? {
        if start.elapsed() > Duration::from_secs(5) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

#[test]
fn releasing_the_job_preserves_the_child_after_its_owner_drops() -> io::Result<()> {
    if std::env::var_os("CUTOVER_FIXTURE_DIR")
        .is_some_and(|path| Path::new(&path) == Path::new("."))
    {
        return cutover_child();
    }

    for release in [false, true] {
        let dir = tempfile::tempdir()?;
        let mut command = JobOwnedCommand::new(std::env::current_exe()?);
        command
            .args([
                "--exact",
                "releasing_the_job_preserves_the_child_after_its_owner_drops",
            ])
            .current_dir(dir.path());
        command.env("CUTOVER_FIXTURE_DIR", ".");
        #[cfg(windows)]
        command.env(
            "SystemRoot",
            std::env::var_os("SystemRoot").ok_or(io::ErrorKind::NotFound)?,
        );
        let mut child = command.spawn()?;
        let watch = ProcessWatch::open(child.id())?;
        until(|| dir.path().join("ready").try_exists())?;
        assert!(!watch.has_exited()?);

        if release {
            child.release_on_drop()?;
        }
        drop(child);

        if release {
            assert!(!watch.has_exited()?, "released child died with its owner");
        }
        fs::write(dir.path().join("go"), b"continue")?;
        until(|| watch.has_exited())?;
        if release {
            assert_eq!(
                fs::read(dir.path().join("done"))?,
                b"completed after owner drop"
            );
        } else {
            assert!(!dir.path().join("done").try_exists()?);
        }
    }
    Ok(())
}

fn cutover_child() -> io::Result<()> {
    let dir = Path::new(".");
    fs::write(dir.join("ready"), b"ready")?;
    until(|| dir.join("go").try_exists())?;
    fs::write(dir.join("done"), b"completed after owner drop")
}

#[cfg(unix)]
#[test]
fn stop_allows_cleanup_but_escalates_when_term_is_ignored() -> io::Result<()> {
    use std::os::unix::process::ExitStatusExt;
    for (trap, exit_code, signal) in [("exit 29", Some(29), None), ("", None, Some(9))] {
        let dir = tempfile::tempdir()?;
        let mut command = JobOwnedCommand::new("/bin/sh");
        command.current_dir(dir.path()).args([
            "-c",
            "trap \"$1\" TERM; : > ready; while :; do :; done",
            "sh",
            trap,
        ]);
        let mut child = command.spawn()?;
        until(|| dir.path().join("ready").try_exists())?;
        let status = child.stop(Duration::from_millis(300))?;
        assert_eq!((status.code(), status.signal()), (exit_code, signal));
        assert_eq!(child.try_wait()?, Some(status));
    }
    Ok(())
}
