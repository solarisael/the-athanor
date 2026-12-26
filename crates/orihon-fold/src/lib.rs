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
}

/// Append one redacted turn. `Fold` mode also builds every fold the archive still lacks.
///
/// The turn is stored before folding starts, so an error that names a recorded turn
/// must not be retried. The next sync builds the missing folds.
pub async fn record_unit(
    archive: &impl Archive,
    mode: OrihonMode,
    text: &str,
    condenser: &impl Condenser,
) -> Result<Record> {
    if mode == OrihonMode::Off {
        return Err(Refusal::RecordingOff.into());
    }

    let seq = archive.next_seq().await?;
    let unit = Entry::new(Key::Unit(seq), text)?;
    archive.save(&unit).await?;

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
    })
}
