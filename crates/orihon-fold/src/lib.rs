//! Records turns into an Orihon archive, folds them, and reads them back.
//!
//! Every function works on any `orihon::Archive` and sees only that archive's room.
//! Callers hold the room's recording lock. A racing append is refused, never overwritten.
mod condense;
mod folds;
mod search;
mod view;

pub use condense::{Condenser, ExtractiveCondenser, MAX_SUMMARY_BYTES};
pub use folds::{is_missing, sync_folds, widest_fold};
pub use search::{Hit, SEARCH_WINDOW, search_through, search_units};
pub use view::{FoldView, MAX_TAIL_BYTES, fold_view};

use anyhow::{Context, Result};
use hearth::machines::orihon::OrihonMode;
use hearth_ids::TurnOrigin;
use orihon::{Archive, Entry, Key};

/// Refusals a caller can answer. Find one with `anyhow::Error::downcast_ref`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Refusal {
    #[error("orihon recording is off")]
    RecordingOff,
    #[error("the raw Orihon tail exceeds {} bytes", MAX_TAIL_BYTES)]
    TailTooLarge,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Record {
    pub seq: u64,
    pub digest: String,
    /// Nodes this call built, including any left over from `Log` mode.
    pub folded_nodes: u32,
    /// The archive already held this turn. The other fields describe the stored one.
    pub replayed: bool,
}

/// What was said, and where when the caller knows.
#[derive(Clone, Copy, Debug)]
pub struct Turn<'a> {
    pub text: &'a str,
    pub origin: Option<&'a TurnOrigin>,
}

/// Append one redacted turn, unless its source turn is already stored: the first copy stays, even
/// when the text differs. `Fold` mode also builds every fold the archive still lacks.
///
/// The turn is stored before folding starts, so an error can name a recorded turn. Only a turn with
/// a `source_turn_id` is safe to send again.
pub async fn record_unit(
    archive: &impl Archive,
    mode: OrihonMode,
    turn: Turn<'_>,
    condenser: &impl Condenser,
) -> Result<Record> {
    if mode == OrihonMode::Off {
        return Err(Refusal::RecordingOff.into());
    }

    let stored = find(archive, turn.origin).await?;
    let replayed = stored.is_some();
    let unit = match stored {
        Some(unit) => unit,
        None => append(archive, turn).await?,
    };
    let seq = unit.key().first();
    let folded_nodes = if mode == OrihonMode::Fold {
        folds::fold_through(archive, condenser, seq + 1)
            .await
            .with_context(|| format!("Orihon turn {seq} is recorded but not folded"))?
    } else {
        0
    };

    Ok(Record {
        seq,
        digest: unit.digest().to_owned(),
        folded_nodes,
        replayed,
    })
}

async fn find(archive: &impl Archive, origin: Option<&TurnOrigin>) -> Result<Option<Entry>> {
    let Some((harness, turn)) =
        origin.and_then(|origin| Some((&origin.harness, origin.source_turn_id.as_ref()?)))
    else {
        return Ok(None);
    };

    match archive.find_turn(harness, turn).await? {
        Some(seq) => archive.load(Key::Unit(seq)).await.map(Some),
        None => Ok(None),
    }
}

async fn append(archive: &impl Archive, turn: Turn<'_>) -> Result<Entry> {
    let seq = archive.next_seq().await?;
    let unit = Entry::new(Key::Unit(seq), turn.text)?.said_by(turn.origin.cloned());
    archive.save(&unit).await?;

    Ok(unit)
}
