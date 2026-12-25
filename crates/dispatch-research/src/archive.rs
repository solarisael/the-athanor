//! Bounded Orihon pages over either archive backend.
use dispatch_context::{refuse, storage};
use orihon::{Archive, Entry, Key, Span};
use protocol::{
    Failure, FailureClass,
    commands::research::{OrihonEntry, OrihonRead, Reply},
};

const MAX_ENTRIES: usize = 64;
/// One archived unit can exceed this, so every page admits its first entry.
const PAGE_BYTES: usize = 512 * 1024;

pub async fn read_archive(archive: &impl Archive, read: &OrihonRead) -> Result<Reply, Failure> {
    let end = archive.next_seq().await.map_err(storage)?;

    let (entries, next) = match *read {
        OrihonRead::Range { start, limit } => {
            let count = limit.map_or(MAX_ENTRIES, |n| usize::from(n.get()));
            page(archive, start, end, count.min(MAX_ENTRIES), false).await?
        }
        OrihonRead::View { start, end: cut } => {
            let stop = cut.map_or(end, |cut| cut.min(end));
            page(archive, start, stop, MAX_ENTRIES, true).await?
        }
        OrihonRead::Unfold { level, first } => (unfold(archive, level, first).await?, None),
    };

    Ok(Reply::OrihonRead { entries, end, next })
}

async fn page(
    archive: &impl Archive,
    start: u64,
    stop: u64,
    count: usize,
    folded: bool,
) -> Result<(Vec<OrihonEntry>, Option<u64>), Failure> {
    let mut entries = Vec::new();
    let mut bytes = 0;
    let mut cursor = start;

    while cursor < stop && entries.len() < count {
        let entry = if folded {
            widest(archive, cursor, stop).await?
        } else {
            archive.load(Key::Unit(cursor)).await.map_err(storage)?
        };

        bytes += entry.text().len();
        if bytes > PAGE_BYTES && !entries.is_empty() {
            break;
        }

        cursor = match entry.key() {
            Key::Unit(seq) => seq,
            Key::Node(span) => span.last(),
        } + 1;
        entries.push(wire(&entry));
    }

    Ok((entries, (cursor < stop).then_some(cursor)))
}

/// Folds may lag behind the archive. Try narrower ones before the original unit.
async fn widest(archive: &impl Archive, first: u64, stop: u64) -> Result<Entry, Failure> {
    let top = first.trailing_zeros().min((stop - first).ilog2()) as u8;

    for span in (0..=top).rev().filter_map(|level| Span::new(first, level)) {
        match archive.load(Key::Node(span)).await {
            Err(error) if absent(&error) => {}
            found => return found.map_err(storage),
        }
    }
    archive.load(Key::Unit(first)).await.map_err(storage)
}

async fn unfold(
    archive: &impl Archive,
    level: u8,
    first: u64,
) -> Result<Vec<OrihonEntry>, Failure> {
    let span = Span::new(first, level).ok_or_else(|| {
        refuse(
            FailureClass::InvalidInput,
            "invalid_fold",
            "No Orihon fold can have this level and first sequence",
        )
    })?;
    archive.load(Key::Node(span)).await.map_err(|error| {
        if absent(&error) {
            refuse(
                FailureClass::NotFound,
                "fold_absent",
                "This Orihon fold has not been written",
            )
        } else {
            storage(error)
        }
    })?;

    let keys = match span.children() {
        Some(children) => children.map(Key::Node).to_vec(),
        None => vec![Key::Unit(first)],
    };
    let mut entries = Vec::with_capacity(keys.len());
    for key in keys {
        entries.push(wire(&archive.load(key).await.map_err(storage)?));
    }
    Ok(entries)
}

fn wire(entry: &Entry) -> OrihonEntry {
    let text = entry.text().to_owned();
    match entry.key() {
        Key::Unit(seq) => OrihonEntry::Unit { seq, text },
        Key::Node(span) => OrihonEntry::Fold {
            level: span.level(),
            first: span.first(),
            last: span.last(),
            text,
        },
    }
}

fn absent(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<sqlx::Error>(),
        Some(sqlx::Error::RowNotFound)
    ) || error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}
