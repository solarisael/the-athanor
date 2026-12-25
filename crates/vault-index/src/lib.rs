//! File-authoritative retrieval. A search builds statistics for just this query.
#[cfg(unix)]
#[path = "unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;
mod rank;
mod walk;

use protocol::RecallHit;
use std::path::Path;

pub use std::io::Error;
pub const MAX_FILE_BYTES: usize = 512 * 1024;

#[derive(Debug, Default)]
pub struct Search {
    pub hits: Vec<RecallHit>,
    pub warnings: Vec<String>,
}

/// Resolve the root without following links, including links in ancestor components.
pub fn search(root: &Path, query: &str, limit: usize) -> Result<Search, Error> {
    if root.as_os_str().is_empty() {
        return Err(Error::new(
            std::io::ErrorKind::InvalidInput,
            "empty Vault root",
        ));
    }

    match platform::root(root) {
        Ok(dir) => search_open(&dir, query, limit),
        Err(error) if error.kind() == std::io::ErrorKind::InvalidInput => Ok(Search {
            hits: Vec::new(),
            warnings: vec![error.to_string()],
        }),
        Err(error) => Err(error),
    }
}

/// Search below the room's open descriptor, even if its original name is replaced.
#[cfg(unix)]
pub fn search_dir(root: &std::fs::File, query: &str, limit: usize) -> Result<Search, Error> {
    search_open(root, query, limit)
}

fn search_open(root: &platform::Dir, query: &str, limit: usize) -> Result<Search, Error> {
    let mut index = rank::Index::new(query);
    let mut warnings = Vec::new();
    walk::scan(root, &mut warnings, &mut index)?;

    Ok(Search {
        hits: index.rank(limit),
        warnings,
    })
}
