//! Origins of a Vault book's pages, in small files beside them. A page keeps its own format, so an
//! older Host still reads the book. Callers hold the room's recording lock.
use std::{
    fs::File,
    io::{ErrorKind, Read, Write},
    path::Path,
};

use anyhow::{Context, Result, bail};
use hearth_ids::{NonEmptyText, Slug, TurnOrigin};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

const MAX_BYTES: u64 = 16 * 1024;

/// The digest binds an origin to its page. A crash can leave an origin without the page it was for,
/// and the next page at that place must not inherit it.
#[derive(Serialize, Deserialize)]
struct Bound {
    page: String,
    origin: TurnOrigin,
}

/// An anonymous page can have the same digest as an interrupted write at this coordinate.
pub fn save(book: &Path, seq: u64, page: &str, origin: Option<&TurnOrigin>) -> Result<()> {
    let name = format!("origin-{seq}");
    let Some(origin) = origin else {
        return match std::fs::remove_file(book.join(name)) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        };
    };
    let bound = Bound {
        page: page.to_owned(),
        origin: origin.clone(),
    };
    write(book, &name, &bound)?;

    if let Some(turn) = &origin.source_turn_id {
        write(book, &turn_file(&origin.harness, turn), &seq)?;
    }
    Ok(())
}

pub fn load(book: &Path, seq: u64, page: &str) -> Result<Option<TurnOrigin>> {
    let bound: Option<Bound> = read(book, &format!("origin-{seq}"))?;

    Ok(bound
        .filter(|bound| bound.page == page)
        .map(|bound| bound.origin))
}

/// Where the book may hold this turn. The caller checks that the page there has this origin.
pub fn find(book: &Path, harness: &Slug, turn: &NonEmptyText<256>) -> Result<Option<u64>> {
    read(book, &turn_file(harness, turn))
}

fn turn_file(harness: &Slug, turn: &NonEmptyText<256>) -> String {
    // A slug cannot hold a NUL, so no other pair hashes the same bytes.
    let key = format!("{}\0{}", harness.as_str(), turn.as_str());

    format!("turn-{:x}", Sha256::digest(key))
}

fn write(book: &Path, name: &str, value: &impl Serialize) -> Result<()> {
    let mut draft = tempfile::NamedTempFile::new_in(book)?;
    serde_json::to_writer(&mut draft, value)?;
    draft.flush()?;
    draft.as_file().sync_all()?;
    draft
        .persist(book.join(name))
        .map_err(|error| error.error)?;

    Ok(())
}

fn read<T: DeserializeOwned>(book: &Path, name: &str) -> Result<Option<T>> {
    let path = book.join(name);

    match path.symlink_metadata() {
        Ok(kind) if kind.is_file() => {}
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        _ => bail!("invalid Orihon origin file"),
    }

    let mut text = String::new();
    File::open(path)?
        .take(MAX_BYTES)
        .read_to_string(&mut text)?;

    serde_json::from_str(&text)
        .map(Some)
        .context("damaged Orihon origin file")
}
