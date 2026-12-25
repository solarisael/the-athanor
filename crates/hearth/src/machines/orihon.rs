//! Orihon recording mode and live-view compaction hysteresis (`docs/state-machines/orihon-mode.md`).
//! Replaces `merging: bool` with `OrihonViewMode::{Growing, Compacting}`.

use super::{IllegalTransition, StateAtom, Transition, step_table};
use serde::{Deserialize, Serialize};

pub const MODE_MACHINE: &str = "orihon_mode";
pub const VIEW_MACHINE: &str = "orihon_view";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrihonMode {
    Off,
    Log,
    Fold,
}

impl StateAtom for OrihonMode {
    const NAMES: &'static [(Self, &'static str)] =
        &[(Self::Off, "off"), (Self::Log, "log"), (Self::Fold, "fold")];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrihonModeEvent {
    SetOff,
    SetLog,
    SetFold,
}

impl StateAtom for OrihonModeEvent {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::SetOff, "set_off"),
        (Self::SetLog, "set_log"),
        (Self::SetFold, "set_fold"),
    ];
}

pub const MODE_EDGES: &[(OrihonMode, OrihonModeEvent, OrihonMode)] = {
    use OrihonMode as S;
    use OrihonModeEvent as E;
    &[
        (S::Off, E::SetLog, S::Log),
        (S::Off, E::SetFold, S::Fold),
        (S::Log, E::SetOff, S::Off),
        (S::Log, E::SetFold, S::Fold),
        (S::Fold, E::SetOff, S::Off),
        (S::Fold, E::SetLog, S::Log),
    ]
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrihonViewMode {
    Growing,
    Compacting,
}

impl StateAtom for OrihonViewMode {
    const NAMES: &'static [(Self, &'static str)] =
        &[(Self::Growing, "growing"), (Self::Compacting, "compacting")];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrihonViewEvent {
    ExceedBudget,
    FitWithinBudget,
}

impl StateAtom for OrihonViewEvent {
    const NAMES: &'static [(Self, &'static str)] = &[
        (Self::ExceedBudget, "exceed_budget"),
        (Self::FitWithinBudget, "fit_within_budget"),
    ];
}

pub const VIEW_EDGES: &[(OrihonViewMode, OrihonViewEvent, OrihonViewMode)] = &[
    (OrihonViewMode::Growing, OrihonViewEvent::ExceedBudget, OrihonViewMode::Compacting),
    (OrihonViewMode::Compacting, OrihonViewEvent::FitWithinBudget, OrihonViewMode::Growing),
];

pub fn step_mode(
    room: impl Into<String>,
    from: OrihonMode,
    event: OrihonModeEvent,
) -> Result<(OrihonMode, Transition), IllegalTransition<OrihonMode, OrihonModeEvent>> {
    step_table(MODE_MACHINE, MODE_EDGES, room, from, event)
}

pub fn step_view(
    view_id: impl Into<String>,
    from: OrihonViewMode,
    event: OrihonViewEvent,
) -> Result<(OrihonViewMode, Transition), IllegalTransition<OrihonViewMode, OrihonViewEvent>> {
    step_table(VIEW_MACHINE, VIEW_EDGES, view_id, from, event)
}
