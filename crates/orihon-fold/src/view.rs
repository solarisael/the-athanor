//! A folded prefix that prompt caches can keep, followed by the newest turns verbatim.
use anyhow::{Context, Result};
use hearth::{Transition, machines::orihon::OrihonViewMode};
use orihon::{Archive, Entry, Key, Span, View};

use crate::{
    Refusal,
    condense::ExtractiveCondenser,
    folds::{fold_through, span},
};

/// The raw tail is held in memory and sent whole. One unit of the largest size still fits.
pub const MAX_TAIL_BYTES: usize = orihon::MAX_BODY_BYTES;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FoldView {
    pub view_mode: OrihonViewMode,
    /// Exclusive end of the archive.
    pub end: u64,
    /// The prefix covers `0..cut` and the tail covers `cut..end`.
    pub cut: u64,
    /// One line for each folded span, each ending in a newline.
    pub prefix: String,
    pub tail: Vec<Entry>,
    pub folded_spans: Vec<Span>,
    /// This call's compaction: empty within budget, two once the target is reached, and
    /// one when the view stays `Compacting`.
    pub transitions: Vec<Transition>,
}

/// Fold everything up to a stable cut and return the rest raw.
///
/// `cut` moves only in strides of `tail_units`. Once the archive holds `tail_units` turns,
/// the tail keeps between `tail_units` and `2 * tail_units - 1` of them. Between two moves,
/// the folded nodes never change, so `prefix` is byte-identical from turn to turn.
///
/// Each call compacts from the leaves. While the leaves fit the budget, a move only appends
/// to the prefix. Past the budget, each move can rewrite it, down to the target.
///
/// The view stays `Compacting`, possibly over budget, when the target is smaller than the
/// fully merged frontier: one line of at most 513 bytes for each set bit in `cut`.
///
/// Folds that are still missing are built with `ExtractiveCondenser`. To use another
/// condenser, call `sync_folds` first.
pub async fn fold_view(
    archive: &impl Archive,
    room_id: &str,
    budget_bytes: usize,
    target_bytes: usize,
    tail_units: usize,
) -> Result<FoldView> {
    let mut view = View::new(room_id.to_owned());
    // Nothing to merge yet: this only refuses a target above the budget, before any write.
    view.merge_down(budget_bytes, target_bytes)?;

    let end = archive.next_seq().await?;
    let stride = u64::try_from(tail_units)?;
    let strides = end
        .checked_div(stride)
        .context("an Orihon tail needs at least one unit")?;
    let cut = strides.saturating_sub(1) * stride;
    let tail = load_tail(archive, cut, end).await?;

    fold_through(archive, &ExtractiveCondenser, end).await?;

    // enough: every call loads about two nodes for each folded turn, one at a time. When
    // books reach thousands of turns, add a paged node read to `Archive` or persist the view.
    for seq in 0..cut {
        add_completed(&mut view, archive, seq).await?;
    }
    let transitions = view.merge_down(budget_bytes, target_bytes)?;

    Ok(FoldView {
        view_mode: view.mode(),
        end,
        cut,
        prefix: view.render(cut)?,
        tail,
        folded_spans: view.cut(cut)?,
        transitions,
    })
}

async fn load_tail(archive: &impl Archive, cut: u64, end: u64) -> Result<Vec<Entry>> {
    let mut tail = Vec::new();
    let mut bytes = 0;

    for seq in cut..end {
        let unit = archive.load(Key::Unit(seq)).await?;
        bytes += unit.text().len();

        if bytes > MAX_TAIL_BYTES {
            return Err(Refusal::TailTooLarge.into());
        }
        tail.push(unit);
    }

    Ok(tail)
}

/// Add the leaf at `seq` and each branch that ends there, children before parents.
async fn add_completed(view: &mut View, archive: &impl Archive, seq: u64) -> Result<()> {
    let end = seq + 1;

    for level in 0..=end.trailing_zeros() {
        let span = span(end - (1 << level), level)?;
        view.add(archive.load(Key::Node(span)).await?)?;
    }

    Ok(())
}
