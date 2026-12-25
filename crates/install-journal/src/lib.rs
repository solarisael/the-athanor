//! An exclusive installer session. Reopen after an I/O error: a durable transition
//! may have reached disk even when the operation could not report success.

mod record;

use std::fs::File;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use hearth::machines::StateAtom;
use hearth::machines::install::{InstallEvent as Event, InstallPhase as Phase};
use hearth_ids::Sha256Hex;
use record::{Backup, Change, Failure, Record};
use release_store::{Release, current, lock, set_current, stage, verify};

pub struct Journal {
    _lock: File,
    root: PathBuf,
    record: Option<Record>,
    active: Option<Active>,
}

#[derive(Debug)]
pub struct Active {
    pub version: String,
    pub mode: String,
    pub phase: String,
    pub dir: PathBuf,
    manifest_sha256: Sha256Hex,
}

impl Journal {
    /// Acquire install.lock, undo an interrupted change and verify the retained releases.
    pub fn open(root: &Path) -> Result<Self> {
        let guard = lock(root)?;
        let mut record = Record::read(root)?;
        let active = match &mut record {
            Some(entry) => entry.recover(root)?,
            None => {
                ensure!(current(root)?.is_none(), "active pointer without journal");
                None
            }
        };

        Ok(Self {
            _lock: guard,
            root: root.to_owned(),
            record,
            active,
        })
    }

    pub fn active(&self) -> Option<&Active> {
        self.active.as_ref()
    }

    pub fn activate(&mut self, bundle: &Path, release: Release, mode: &str) -> Result<()> {
        if let Some(active) = self.active() {
            ensure!(active.mode == mode, "cannot switch installation mode");
        }

        let backup = Backup::from_active(self.active())?;
        let mut next = Record::new(mode, Change::Activate(release), backup)?;
        self.begin(&mut next)?;

        let release = next.candidate().context("missing install candidate")?;
        stage(&self.root, bundle, release)?;
        self.active = next.commit(&self.root)?;
        self.record = Some(next);

        Ok(())
    }

    /// Roll back a committed upgrade exactly once. Never roll forward by swapping pins.
    pub fn rollback(&mut self) -> Result<()> {
        let committed = self
            .record
            .as_ref()
            .context("no installation to roll back")?;

        ensure!(committed.phase == Phase::Committed, "no committed upgrade");
        let release = committed.candidate().context("no installed release")?;
        let mut next = Record::new(
            &committed.mode,
            Change::Restore(release.clone()),
            committed.rollback.clone(),
        )?;
        self.begin(&mut next)?;

        self.active = next.recover(&self.root)?;
        self.record = Some(next);

        Ok(())
    }

    /// Only deactivate the installation. No release tree or user data is removed.
    pub fn uninstall(&mut self) -> Result<()> {
        let active = self.active().context("no installed release")?;
        let mut next = Record::new(
            &active.mode,
            Change::Uninstall,
            Backup::from_active(Some(active))?,
        )?;
        self.begin(&mut next)?;

        self.active = next.commit(&self.root)?;
        self.record = Some(next);

        Ok(())
    }

    fn begin(&mut self, next: &mut Record) -> Result<()> {
        // An interrupted write invalidates this session's snapshot. Never reset that transaction.
        ensure!(
            Record::read(&self.root)? == self.record,
            "journal changed; reopen to recover"
        );
        if let Some(previous) = &self.record {
            previous.check_backup(&self.root)?;
        }

        next.check_start(&self.root)?;
        self.active = None;

        next.advance(&self.root, Event::BeginStage)
    }
}

impl Record {
    fn check_start(&self, root: &Path) -> Result<()> {
        let initial = match self.change {
            Change::Restore(_) => self.candidate_version(),
            _ => self.rollback.version(),
        };

        ensure!(
            current(root)?.as_deref() == initial,
            "current pointer changed before activation"
        );

        Ok(())
    }

    fn commit(&mut self, root: &Path) -> Result<Option<Active>> {
        self.verify_previous(root)?;
        self.check_start(root)?;
        self.save_backup(root)?;
        self.advance(root, Event::BackupDone)?;

        let dir = self.verify_candidate(root)?;
        self.check_backup(root)?;
        self.check_start(root)?;
        self.advance(root, Event::BeginActivate)?;

        set_current(root, self.candidate_version())?;
        self.advance(root, Event::Commit)?;

        self.snapshot(root, self.candidate(), dir)
    }

    fn recover(&mut self, root: &Path) -> Result<Option<Active>> {
        let dir = match self.phase {
            Phase::Idle | Phase::Failed => bail!(
                "installation journal requires repair: {:?}",
                self.diagnostic
            ),
            Phase::Committed => {
                self.check_backup(root)?;
                self.verify_previous(root)?;
                let dir = self.verify_candidate(root)?;

                return self.snapshot(root, self.candidate(), dir);
            }
            Phase::RolledBack => {
                self.check_backup(root)?;
                self.verify_previous(root)?
            }
            Phase::Staging | Phase::BackedUp | Phase::Activating | Phase::RollingBack => {
                self.undo(root)?
            }
        };

        let previous = self.rollback.release();

        self.snapshot(root, previous.as_ref(), dir)
    }

    fn undo(&mut self, root: &Path) -> Result<Option<PathBuf>> {
        // Staging cannot enter RollingBack until a backup is durable. A fresh
        // install backs up explicit absence; an explicit rollback already has a backup.
        if self.phase == Phase::Staging {
            if let Err(error) = self.check_start(root).and_then(|()| self.save_backup(root)) {
                return self.abort(root, Failure::BackupUnavailable, error);
            }

            self.advance(root, Event::BackupDone)?;
        }

        if self.phase != Phase::RollingBack {
            self.advance(root, Event::BeginRollback)?;
        }

        let dir = match self.restore(root) {
            Ok(dir) => dir,
            Err(error) => return self.abort(root, Failure::RestoreRefused, error),
        };
        self.advance(root, Event::RollbackDone)?;

        Ok(dir)
    }

    fn restore(&self, root: &Path) -> Result<Option<PathBuf>> {
        let dir = self.verify_previous(root)?;
        self.check_backup(root)?;
        let pointer = current(root)?;

        if pointer.as_deref() != self.rollback.version() {
            ensure!(
                pointer.as_deref() == self.candidate_version(),
                "unrelated current pointer; refusing rollback"
            );
            set_current(root, self.rollback.version())?;
        }

        Ok(dir)
    }

    fn verify_candidate(&self, root: &Path) -> Result<Option<PathBuf>> {
        self.candidate()
            .map(|release| verify(root, release))
            .transpose()
    }

    fn verify_previous(&self, root: &Path) -> Result<Option<PathBuf>> {
        self.rollback
            .release()
            .map(|release| verify(root, &release))
            .transpose()
            .context("cannot verify previous release")
    }

    fn snapshot(
        &self,
        root: &Path,
        release: Option<&Release>,
        dir: Option<PathBuf>,
    ) -> Result<Option<Active>> {
        let version = release.map(|entry| entry.version.as_str());

        ensure!(
            current(root)?.as_deref() == version,
            "current pointer disagrees with journal"
        );
        let Some(release) = release else {
            return Ok(None);
        };

        Ok(Some(Active {
            version: release.version.clone(),
            manifest_sha256: Sha256Hex::parse(&release.manifest_sha256)?,
            mode: self.mode.clone(),
            phase: self.phase.as_str().to_owned(),
            dir: dir.context("missing verified release directory")?,
        }))
    }
}
