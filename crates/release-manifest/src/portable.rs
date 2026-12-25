//! Apply the same path rules on both builders, before the target OS can
//! normalize separators, device names, alternate streams or short-name aliases.

use std::collections::HashMap;

use anyhow::{Result, ensure};

use crate::{Component, MANIFEST_FILE};

pub(super) const MAX_DEPTH: usize = 64;

pub(super) fn check_name(name: &str) -> Result<()> {
    let portable = name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._-+@ ".contains(&b));

    ensure!(
        portable && (1..=255).contains(&name.len()),
        "invalid portable file name"
    );
    ensure!(!name.ends_with(['.', ' ']), "unsafe path segment {name:?}");

    let stem = name
        .split_once('.')
        .map_or(name, |(base, _)| base)
        .trim_end();
    let reserved = matches!(
        stem.to_ascii_uppercase().as_bytes(),
        b"CON"
            | b"PRN"
            | b"AUX"
            | b"NUL"
            | [b'C', b'O', b'M', b'0'..=b'9']
            | [b'L', b'P', b'T', b'0'..=b'9']
    );

    ensure!(!reserved, "reserved device name {name:?}");

    Ok(())
}

pub(super) fn validate(files: &mut [Component]) -> Result<()> {
    ensure!(!files.is_empty(), "empty release");

    // A folded path is either a file (None) or a directory with one exact spelling.
    let mut names = HashMap::from([(MANIFEST_FILE.to_owned(), None)]);
    for file in files.iter() {
        let path = file.path();

        ensure!(
            path.split('/').count() <= MAX_DEPTH,
            "component nested too deeply"
        );
        for name in path.split('/') {
            check_name(name)?;
        }
        for (end, _) in path.match_indices('/') {
            let dir = &path[..end];
            let spelling = names.entry(dir.to_ascii_lowercase()).or_insert(Some(dir));

            ensure!(*spelling == Some(dir), "ambiguous directory {dir}");
        }

        ensure!(
            names.insert(path.to_ascii_lowercase(), None).is_none(),
            "ambiguous component {path}"
        );
    }

    files.sort_unstable_by(|left, right| left.path.cmp(&right.path));

    Ok(())
}
