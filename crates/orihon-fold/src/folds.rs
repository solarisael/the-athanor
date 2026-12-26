//! Builds the missing nodes of a room's binary fold tree.
use anyhow::{Context, Result, bail};
use orihon::{Archive, Entry, Key, Span};

use crate::condense::{Condenser, LINE_BYTES, MAX_SUMMARY_BYTES, one_line};

const MAX_RECUTS: usize = 3;

/// Build every leaf and complete branch the archive lacks. Returns the number built.
pub async fn sync_folds(archive: &impl Archive, condenser: &impl Condenser) -> Result<u32> {
    let end = archive.next_seq().await?;

    fold_through(archive, condenser, end).await
}

/// True when the archive holds nothing at the key. Damaged content stays an error.
///
/// A file fold whose own child file is gone also reads as missing. Rebuilding it checks
/// the new child against the digest in the surviving parent.
pub fn is_missing(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<sqlx::Error>(),
        Some(sqlx::Error::RowNotFound)
    ) || error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}

/// Fold units `0..end`. Archives store a branch only after both children, so one stored
/// node proves its whole subtree and an up-to-date book costs O(log end) loads.
pub(crate) async fn fold_through(
    archive: &impl Archive,
    condenser: &impl Condenser,
    end: u64,
) -> Result<u32> {
    // Complete folds in unit order. Equal neighbours merge, like carries in a binary counter.
    let mut frontier: Vec<(Span, Entry)> = Vec::new();
    let mut next = 0;
    let mut built = 0;

    while next < end {
        let (mut span, mut node) = match widest_fold(archive, next, end).await? {
            Some(stored) => stored,
            None => {
                built += 1;
                build_leaf(archive, condenser, next).await?
            }
        };

        while let Some((_, left)) = frontier.pop_if(|(left, _)| left.sibling() == span) {
            let summary = condenser.branch(left.text(), node.text()).await?;
            node = bounded(&summary, |line| Entry::branch(&left, &node, line))?;
            archive.save(&node).await?;
            span = span.parent().context("Orihon tree depth exceeded")?;
            built += 1;
        }
        next = span.last() + 1;
        frontier.push((span, node));
    }

    Ok(built)
}

/// The widest stored fold that starts at `first` and covers nothing from `end` on.
/// `None` when no such fold is stored or the range is empty.
pub async fn widest_fold(
    archive: &impl Archive,
    first: u64,
    end: u64,
) -> Result<Option<(Span, Entry)>> {
    let Some(widest) = end.saturating_sub(first).checked_ilog2() else {
        return Ok(None);
    };

    for level in (0..=widest.min(first.trailing_zeros())).rev() {
        let span = span(first, level)?;

        match archive.load(Key::Node(span)).await {
            Err(error) if is_missing(&error) => {}
            found => return Ok(Some((span, found?))),
        }
    }

    Ok(None)
}

async fn build_leaf(
    archive: &impl Archive,
    condenser: &impl Condenser,
    seq: u64,
) -> Result<(Span, Entry)> {
    let unit = archive
        .load(Key::Unit(seq))
        .await
        .with_context(|| format!("Orihon turn {seq} cannot be read"))?;
    let summary = condenser.leaf(unit.text()).await?;
    let node = bounded(&summary, |line| Entry::leaf(&unit, line))?;
    archive.save(&node).await?;

    Ok((span(seq, 0)?, node))
}

pub(crate) fn span(first: u64, level: u32) -> Result<Span> {
    Span::new(first, u8::try_from(level)?).context("invalid Orihon fold coordinate")
}

/// A mask can be longer than the text it replaces, so the cap applies after redaction too.
/// A cut can also turn other text into valid JSON, where redaction masks more values and
/// the text grows again. Each cut therefore needs its own check.
fn bounded(summary: &str, entry: impl Fn(&str) -> Result<Entry>) -> Result<Entry> {
    let mut node = entry(&one_line(summary, LINE_BYTES))?;

    for _ in 0..MAX_RECUTS {
        if node.text().len() <= MAX_SUMMARY_BYTES {
            return Ok(node);
        }
        node = entry(&one_line(node.text(), LINE_BYTES))?;
    }

    if node.text().len() > MAX_SUMMARY_BYTES {
        bail!("Orihon summary exceeds {MAX_SUMMARY_BYTES} bytes after redaction");
    }

    Ok(node)
}
