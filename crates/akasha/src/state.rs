use std::{
    env, io,
    path::{Path, PathBuf},
};

pub const STATE_DIR: &str = "ATHANOR_STATE_DIR";
#[derive(Debug, PartialEq, Eq)]
pub enum StateRootSource {
    Environment,
    DevelopmentCheckout,
}
#[derive(Debug, thiserror::Error)]
pub enum StateRootError {
    #[error("set ATHANOR_STATE_DIR to the absolute state root")]
    Unset,
    #[error("ATHANOR_STATE_DIR must be absolute")]
    Relative,
}
impl From<StateRootError> for io::Error {
    fn from(e: StateRootError) -> Self {
        Self::new(io::ErrorKind::InvalidInput, e)
    }
}

pub fn resolve_state_root() -> Result<(PathBuf, StateRootSource), StateRootError> {
    let configured = env::var_os(STATE_DIR).map(PathBuf::from);
    resolve(configured, env::current_exe().ok())
}

fn resolve(
    configured: Option<PathBuf>,
    exe: Option<PathBuf>,
) -> Result<(PathBuf, StateRootSource), StateRootError> {
    if let Some(path) = configured.filter(|p| !p.as_os_str().is_empty()) {
        return path
            .is_absolute()
            .then_some((path, StateRootSource::Environment))
            .ok_or(StateRootError::Relative);
    }
    // An installed executable cannot trust paths baked in on the build machine.
    let target = Path::new(env!("ATHANOR_BUILD_TARGET_DIR"))
        .canonicalize()
        .map_err(|_| StateRootError::Unset)?;
    let binary = exe
        .and_then(|path| path.canonicalize().ok())
        .ok_or(StateRootError::Unset)?;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .ok_or(StateRootError::Unset)?;
    binary
        .starts_with(target)
        .then(|| (root.join("state"), StateRootSource::DevelopmentCheckout))
        .ok_or(StateRootError::Unset)
}

pub fn state_root() -> Result<PathBuf, StateRootError> {
    Ok(resolve_state_root()?.0)
}
pub fn substrate_state_dir() -> Result<PathBuf, StateRootError> {
    Ok(state_root()?.join("substrate"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn installed_binary_never_guesses_a_build_path() {
        assert!(matches!(
            resolve(Some("relative".into()), env::current_exe().ok()),
            Err(StateRootError::Relative)
        ));
        assert!(matches!(resolve(None, None), Err(StateRootError::Unset)));
        assert_eq!(
            resolve(None, env::current_exe().ok()).unwrap().1,
            StateRootSource::DevelopmentCheckout
        );
    }
}
