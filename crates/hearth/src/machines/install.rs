//! Atomic install, activation, and rollback journal state machine (`docs/state-machines/install-current.md`).
//! Couples `previous_version` and `backup_path` inside `RollbackTarget` so half-present state is unconstructible.

use super::{IllegalTransition, StateAtom, Transition, step_table};
use hearth_ids::NonEmptyText;
use serde::{Deserialize, Serialize};

pub const MACHINE: &str = "install_current";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RollbackTarget {
    pub previous_version: NonEmptyText<64>,
    pub backup_path: NonEmptyText<256>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallPhase {
    Idle,
    Staging,
    BackedUp,
    Activating,
    Committed,
    RollingBack,
    RolledBack,
    Failed,
}

impl StateAtom for InstallPhase {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::Idle, "idle"),
        (Self::Staging, "staging"),
        (Self::BackedUp, "backed_up"),
        (Self::Activating, "activating"),
        (Self::Committed, "committed"),
        (Self::RollingBack, "rolling_back"),
        (Self::RolledBack, "rolled_back"),
        (Self::Failed, "failed"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallEvent {
    BeginStage,
    BackupDone,
    BeginActivate,
    Commit,
    BeginRollback,
    RollbackDone,
    Abort,
}

impl StateAtom for InstallEvent {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::BeginStage, "begin_stage"),
        (Self::BackupDone, "backup_done"),
        (Self::BeginActivate, "begin_activate"),
        (Self::Commit, "commit"),
        (Self::BeginRollback, "begin_rollback"),
        (Self::RollbackDone, "rollback_done"),
        (Self::Abort, "abort"),
    ];
}

pub const EDGES: &[(InstallPhase, InstallEvent, InstallPhase)] = {
    use InstallEvent as E;
    use InstallPhase as S;
    &[
        (S::Idle, E::BeginStage, S::Staging),
        (S::Staging, E::BackupDone, S::BackedUp),
        (S::Staging, E::Abort, S::Failed),
        (S::BackedUp, E::BeginActivate, S::Activating),
        (S::BackedUp, E::BeginRollback, S::RollingBack),
        (S::Activating, E::Commit, S::Committed),
        (S::Activating, E::BeginRollback, S::RollingBack),
        (S::RollingBack, E::RollbackDone, S::RolledBack),
        (S::RollingBack, E::Abort, S::Failed),
    ]
};

pub fn step(
    install_id: impl Into<String>,
    from: InstallPhase,
    event: InstallEvent,
) -> Result<(InstallPhase, Transition), IllegalTransition<InstallPhase, InstallEvent>> {
    step_table(MACHINE, EDGES, install_id, from, event)
}
