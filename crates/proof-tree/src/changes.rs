use anyhow::{Context, Result};
use structural_check::{Limits, regressions, supports_path};

use crate::git::{Blobs, bytes, git};

pub struct Change {
    /// The same as `path`, except for a rename.
    pub from: String,
    pub path: String,
    old: Option<String>,
    new: Option<String>,
}

/// Renames keep their baseline. Moving a file does not make its old debt new.
pub fn between(base: &str, tree: &str) -> Result<Vec<Change>> {
    let raw = bytes(&mut git(&[
        "diff-tree",
        "-r",
        "-z",
        "-M",
        "--raw",
        "--no-abbrev",
        "--no-relative",
        "--ignore-submodules=none",
        base,
        tree,
    ]))?;
    let mut fields = raw.split(|byte| *byte == 0).map(String::from_utf8_lossy);
    let mut changes = Vec::new();

    while let Some(header) = fields.next().filter(|header| !header.is_empty()) {
        let mut parts = header.trim_start_matches(':').split(' ');
        let mut part = || parts.next().context("incomplete Git diff");
        let (old_mode, new_mode) = (part()?, part()?);
        let (old, new) = (part()?, part()?);
        let renamed = part()?.starts_with('R');

        let mut path = || fields.next().context("incomplete Git diff");
        let from = path()?.into_owned();
        let path = if renamed {
            path()?.into_owned()
        } else {
            from.clone()
        };

        changes.push(Change {
            from,
            path,
            old: file(old_mode, old),
            new: file(new_mode, new),
        });
    }

    Ok(changes)
}

/// Symbolic links, submodules and absent sides have no source to check.
fn file(mode: &str, id: &str) -> Option<String> {
    mode.starts_with("100").then(|| id.to_owned())
}

pub fn violations(changes: &[Change]) -> Result<Vec<String>> {
    let mut blobs = Blobs::open()?;
    let mut found = Vec::new();

    for change in changes {
        let Some(new) = change.new.as_ref().filter(|_| supports_path(&change.path)) else {
            continue;
        };
        // A file from an exempt path, such as a fixture, was never held to these rules.
        let before = match &change.old {
            Some(old) if supports_path(&change.from) => blobs.read(old)?,
            _ => String::new(),
        };
        let after = blobs.read(new)?;

        found.extend(
            regressions(&change.path, &before, &after, Limits::default())
                .into_iter()
                .filter(|finding| finding.retry)
                .map(|finding| format!("{}: {}", change.path.escape_debug(), finding.message)),
        );
    }

    Ok(found)
}
