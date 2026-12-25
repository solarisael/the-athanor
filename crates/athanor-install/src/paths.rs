use std::env;
use std::path::{Component, Path, PathBuf, absolute};

use anyhow::{Context, Result, ensure};
use clap::Args;

#[derive(Args)]
pub struct Installation {
    /// Installation directory. Defaults to $XDG_DATA_HOME/athanor (or ~/.local/share/athanor) on Linux and %LOCALAPPDATA%/Athanor on Windows.
    #[arg(long, value_name = "DIR")]
    root: Option<PathBuf>,
}

impl Installation {
    pub fn resolve(self) -> Result<PathBuf> {
        match self.root {
            Some(path) => checked(&path),
            None => checked(&default_root()?),
        }
    }
}

// Don't canonicalize: the store and manifest verifier need to see every symlink.
// Match path components independently of HOME, which a sandbox can replace.
pub fn checked(path: &Path) -> Result<PathBuf> {
    ensure!(
        !path.components().any(|part| part == Component::ParentDir),
        "parent traversal is not permitted"
    );
    let full = absolute(path)?;
    #[cfg(windows)]
    let (comparison, project) = (
        PathBuf::from(full.as_os_str().to_ascii_lowercase()),
        "projects/the-athanor",
    );
    #[cfg(not(windows))]
    let (comparison, project) = (&full, "Projects/the-athanor");

    let protected = comparison
        .ancestors()
        .any(|dir| dir.ends_with(".local/state/athanor") || dir.ends_with(project));

    ensure!(!protected, "refusing a protected live Athanor path");
    Ok(full)
}

fn absolute_env(key: &str) -> Option<PathBuf> {
    env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

#[cfg(windows)]
fn default_root() -> Result<PathBuf> {
    let base = absolute_env("LOCALAPPDATA").context("set LOCALAPPDATA or pass --root")?;

    Ok(base.join("Athanor"))
}

#[cfg(not(windows))]
fn default_root() -> Result<PathBuf> {
    if let Some(data) = absolute_env("XDG_DATA_HOME") {
        return Ok(data.join("athanor"));
    }

    let home = absolute_env("HOME").context("set HOME or XDG_DATA_HOME, or pass --root")?;

    Ok(home.join(".local/share/athanor"))
}
