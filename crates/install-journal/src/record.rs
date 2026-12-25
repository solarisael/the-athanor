//! Durable transaction identity, event history and the two ends of the pointer change.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use hearth::machines::install::{
    InstallEvent as Event, InstallPhase as Phase, RollbackTarget, step,
};
use hearth_ids::{NonEmptyText, Sha256Hex};
use release_store::{Release, atomic_write, read_optional};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const JOURNAL: &str = "install.journal.json";
const BACKUP: &str = "current.backup";

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    id: Uuid,
    pub phase: Phase,
    events: Vec<Event>,
    pub mode: String,
    pub change: Change,
    pub rollback: Backup,
    pub diagnostic: Option<Failure>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Change {
    Activate(Release),
    Restore(Release),
    Uninstall,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Backup {
    Absent,
    Present {
        target: RollbackTarget,
        manifest_sha256: Sha256Hex,
    },
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Failure {
    BackupUnavailable,
    RestoreRefused,
}

impl Backup {
    pub fn from_active(active: Option<&super::Active>) -> Result<Self> {
        let Some(active) = active else {
            return Ok(Self::Absent);
        };

        Ok(Self::Present {
            target: RollbackTarget {
                previous_version: NonEmptyText::parse(&active.version)?,
                backup_path: NonEmptyText::parse(BACKUP)?,
            },
            manifest_sha256: active.manifest_sha256.clone(),
        })
    }

    pub fn release(&self) -> Option<Release> {
        match self {
            Self::Absent => None,
            Self::Present {
                target,
                manifest_sha256,
            } => Some(Release {
                version: target.previous_version.as_str().to_owned(),
                manifest_sha256: manifest_sha256.as_str().to_owned(),
            }),
        }
    }

    pub fn version(&self) -> Option<&str> {
        match self {
            Self::Absent => None,
            Self::Present { target, .. } => Some(target.previous_version.as_str()),
        }
    }
}

impl Record {
    pub fn new(mode: &str, change: Change, rollback: Backup) -> Result<Self> {
        let record = Self {
            id: Uuid::new_v4(),
            phase: Phase::Idle,
            events: Vec::new(),
            mode: mode.to_owned(),
            change,
            rollback,
            diagnostic: None,
        };
        record.validate_plan()?;

        Ok(record)
    }

    pub fn read(root: &Path) -> Result<Option<Self>> {
        let Some(bytes) = read_optional(&root.join(JOURNAL))? else {
            ensure!(
                read_optional(&root.join(BACKUP))?.is_none(),
                "backup without journal"
            );
            return Ok(None);
        };
        let record: Self = serde_json::from_slice(&bytes).context("invalid install journal")?;
        record.validate_plan()?;

        let mut phase = Phase::Idle;
        for event in &record.events {
            phase = step(record.id.to_string(), phase, *event)?.0;
        }

        ensure!(
            phase == record.phase && phase != Phase::Idle,
            "journal phase disagrees with history"
        );
        ensure!(
            record.diagnostic.is_some() == (phase == Phase::Failed),
            "inconsistent failure record"
        );
        if matches!(record.change, Change::Restore(_)) {
            ensure!(
                !record.events.contains(&Event::BeginActivate),
                "rollback cannot activate a candidate"
            );
        }

        Ok(Some(record))
    }

    fn validate_plan(&self) -> Result<()> {
        ensure!(
            matches!(self.mode.as_str(), "vault" | "postgres"),
            "invalid install mode"
        );
        ensure!(
            self.candidate_version() != self.rollback.version(),
            "release change requires distinct versions"
        );
        if let Backup::Present { target, .. } = &self.rollback {
            ensure!(target.backup_path.as_str() == BACKUP, "invalid backup path");
            semver::Version::parse(target.previous_version.as_str())?;
        } else {
            ensure!(
                matches!(self.change, Change::Activate(_)),
                "missing previous release"
            );
        }

        if let Some(release) = self.candidate() {
            semver::Version::parse(&release.version)?;
            ensure!(
                release.version.len() <= 64,
                "version exceeds rollback limit"
            );
            Sha256Hex::parse(&release.manifest_sha256)?;
        }

        Ok(())
    }

    pub fn advance(&mut self, root: &Path, event: Event) -> Result<()> {
        let (phase, _) = step(self.id.to_string(), self.phase, event)?;
        self.phase = phase;
        self.events.push(event);

        atomic_write(&root.join(JOURNAL), &serde_json::to_vec(self)?)
    }

    pub fn abort<T>(&mut self, root: &Path, failure: Failure, cause: anyhow::Error) -> Result<T> {
        self.diagnostic = Some(failure);
        self.advance(root, Event::Abort)
            .with_context(|| format!("could not record recovery failure: {cause:#}"))?;

        Err(cause.context("install recovery failed"))
    }

    pub fn candidate(&self) -> Option<&Release> {
        match &self.change {
            Change::Activate(release) | Change::Restore(release) => Some(release),
            Change::Uninstall => None,
        }
    }

    pub fn candidate_version(&self) -> Option<&str> {
        self.candidate().map(|release| release.version.as_str())
    }

    // Explicit rollback gets a new transaction id, but must consume the original backup unchanged.
    fn backup_bytes(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&(
            &self.mode,
            &self.rollback,
            self.candidate(),
        ))?)
    }

    pub fn save_backup(&self, root: &Path) -> Result<()> {
        if matches!(self.change, Change::Restore(_)) {
            return self.check_backup(root);
        }

        atomic_write(&root.join(BACKUP), &self.backup_bytes()?)
    }

    pub fn check_backup(&self, root: &Path) -> Result<()> {
        let bytes = read_optional(&root.join(BACKUP))?.context("missing pointer backup")?;

        ensure!(
            bytes == self.backup_bytes()?,
            "pointer backup disagrees with journal"
        );

        Ok(())
    }
}
