//! House-wide state discovery and PostgreSQL maintenance.
use state::{STATE_DIR, StateRootError, StateRootSource};
use std::{
    env,
    path::{Path, PathBuf},
};

pub mod backup;
pub mod state;

/// Only a binary physically under Cargo's target directory may use checkout state.
pub fn resolve_state_root() -> Result<(PathBuf, StateRootSource), StateRootError> {
    let configured = env::var_os(STATE_DIR).unwrap_or_default();

    if !configured.is_empty() {
        return state::configured_root(configured.into());
    }

    let target = Path::new(env!("ATHANOR_BUILD_TARGET_DIR"))
        .canonicalize()
        .map_err(|_| StateRootError::Unset)?;
    let binary = env::current_exe()
        .and_then(|path| path.canonicalize())
        .map_err(|_| StateRootError::Unset)?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .ok_or(StateRootError::Unset)?;

    state::checkout_root(&binary, &target, root)
}

pub fn state_root() -> Result<PathBuf, StateRootError> {
    Ok(resolve_state_root()?.0)
}

pub fn substrate_state_dir() -> Result<PathBuf, StateRootError> {
    Ok(state_root()?.join("substrate"))
}
