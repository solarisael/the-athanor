//! Every operation opens the exclusive journal, recovers interrupted work and verifies
//! retained releases before using the active snapshot. Only install creates a new layout.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use install_journal::{Active, Journal};
use release_store::{check_dir, ensure_dir, inspect};
use semver::Version;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Status {
    pub version: String,
    pub mode: String,
    pub phase: String,
}

/// A second install may advance the release, but never switch an existing data store.
pub fn install(root: &Path, bundle: &Path, mode: &str) -> Result<Status> {
    let directories = layout(mode)?;
    ensure_dir(root)?;
    let mut journal = open(root)?;

    if let Some(current) = journal.active() {
        ensure!(
            current.mode == mode,
            "cannot change the installed storage mode"
        );
        return upgrade(&mut journal, bundle);
    }

    let release = inspect(bundle)?;

    for name in directories {
        let path = root.join(name);
        ensure_dir(&path)?;
        check_layout_dir(&path)?;
    }

    journal.activate(bundle, release, mode)?;
    Ok(receipt(installed(&journal)?))
}

pub fn update(root: &Path, bundle: &Path) -> Result<Status> {
    upgrade(&mut open(root)?, bundle)
}

pub fn rollback(root: &Path) -> Result<Status> {
    let mut journal = open(root)?;
    journal.rollback()?;

    Ok(receipt(installed(&journal)?))
}

/// No active version is a valid recovery result after an interrupted first install.
pub fn recover(root: &Path) -> Result<Option<Status>> {
    Ok(open(root)?.active().map(receipt))
}

pub fn status(root: &Path) -> Result<Status> {
    recover(root)?.context("no active Athanor release")
}

/// Exercise actual write access as well as checking the layout and release digests.
pub fn doctor(root: &Path) -> Result<Status> {
    let journal = open(root)?;
    let current = installed(&journal)?;

    probe_write(root)?;
    for name in layout(&current.mode)? {
        probe_write(&root.join(name))?;
    }

    Ok(receipt(current))
}

/// Select one verified, immutable release for the launcher without locking its lifetime.
pub fn active(root: &Path) -> Result<(PathBuf, String)> {
    let journal = open(root)?;
    let current = installed(&journal)?;

    Ok((current.dir.clone(), current.mode.clone()))
}

/// Deactivate the installation; keep the version directories and all user data.
pub fn uninstall(root: &Path) -> Result<()> {
    open(root)?.uninstall()
}

fn upgrade(journal: &mut Journal, bundle: &Path) -> Result<Status> {
    let current = installed(journal)?;
    let release = inspect(bundle)?;
    let from = Version::parse(&current.version)?;
    let to = Version::parse(&release.version)?;

    ensure!(
        to.cmp_precedence(&from).is_gt(),
        "update requires a newer release than {from}"
    );

    let mode = current.mode.clone();
    journal.activate(bundle, release, &mode)?;

    Ok(receipt(installed(journal)?))
}

fn open(root: &Path) -> Result<Journal> {
    check_layout_dir(root)?;
    let journal = Journal::open(root)?;

    if let Some(current) = journal.active() {
        for name in layout(&current.mode)? {
            check_layout_dir(&root.join(name))?;
        }
    }

    Ok(journal)
}

fn installed(journal: &Journal) -> Result<&Active> {
    journal.active().context("no active Athanor release")
}

fn receipt(current: &Active) -> Status {
    Status {
        version: current.version.clone(),
        mode: current.mode.clone(),
        phase: current.phase.clone(),
    }
}

fn layout(mode: &str) -> Result<&'static [&'static str]> {
    match mode {
        "vault" => Ok(&["releases", "state", "vault"]),
        "postgres" => Ok(&["releases", "state"]),
        _ => bail!("storage mode must be vault or postgres"),
    }
}

fn check_layout_dir(path: &Path) -> Result<()> {
    check_dir(path)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = path.symlink_metadata()?;

        ensure!(
            metadata.uid() == rustix::process::geteuid().as_raw(),
            "installation directory belongs to another user: {}",
            path.display()
        );
        ensure!(
            metadata.mode() & 0o722 == 0o700,
            "installation directory requires owner rwx and no shared writes: {}",
            path.display()
        );
    }

    Ok(())
}

fn probe_write(path: &Path) -> Result<()> {
    tempfile::tempfile_in(path).with_context(|| format!("cannot write in {}", path.display()))?;

    Ok(())
}
