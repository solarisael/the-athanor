use std::{
    io,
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

pub fn configured_root(path: PathBuf) -> Result<(PathBuf, StateRootSource), StateRootError> {
    if !path.is_absolute() {
        return Err(StateRootError::Relative);
    }

    Ok((path, StateRootSource::Environment))
}

/// The discovery edge supplies canonical binary and target paths.
pub(crate) fn checkout_root(
    binary: &Path,
    target: &Path,
    root: &Path,
) -> Result<(PathBuf, StateRootSource), StateRootError> {
    if !binary.starts_with(target) {
        return Err(StateRootError::Unset);
    }

    Ok((root.join("state"), StateRootSource::DevelopmentCheckout))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_binary_never_guesses_a_build_path() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let target = root.join("target");

        assert!(matches!(
            configured_root("relative".into()),
            Err(StateRootError::Relative)
        ));
        assert!(matches!(
            checkout_root(&root.join("target-old/bin"), &target, root),
            Err(StateRootError::Unset)
        ));
        assert_eq!(
            checkout_root(&target.join("debug/bin"), &target, root).unwrap(),
            (root.join("state"), StateRootSource::DevelopmentCheckout)
        );
    }
}
