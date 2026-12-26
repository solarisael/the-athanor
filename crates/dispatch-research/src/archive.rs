//! Bounded Orihon pages over either archive backend.
use dispatch_context::{refuse, storage};
use hearth_ids::Rfc3339Timestamp;
use orihon::{Archive, Entry, Key, Span};
use orihon_pickup::wire;
use protocol::{
    Failure, FailureClass,
    commands::research::{OrihonEntry, OrihonRead, Reply},
};

const DEFAULT_ENTRIES: usize = 64;
const DEFAULT_HITS: usize = 10;
/// One archived unit can exceed this, so every page admits its first entry.
const PAGE_BYTES: usize = 512 * 1024;

pub async fn past(archive: &impl Archive, query: &str) -> Result<Vec<presence::PastTurn>, Failure> {
    let hits = orihon_fold::search_units(archive, query, 4)
        .await
        .map_err(storage)?;
    Ok(hits
        .into_iter()
        .map(|hit| {
            let tag = hit
                .origin
                .map(|origin| origin.tag(origin.time(hit.recorded_at)) + " ");

            presence::PastTurn {
                seq: hit.seq,
                excerpt: tag.unwrap_or_default() + &hit.excerpt,
            }
        })
        .collect())
}

pub async fn read_archive(archive: &impl Archive, read: &OrihonRead) -> Result<Reply, Failure> {
    let end = archive.next_seq().await.map_err(storage)?;

    let (entries, next) = match *read {
        OrihonRead::Search {
            ref query, limit, ..
        } => {
            let count = limit.map_or(DEFAULT_HITS, |n| usize::from(n.get()));
            let hits = orihon_fold::search_through(archive, query.as_str(), count, end)
                .await
                .map_err(storage)?;
            let entries = hits
                .into_iter()
                .map(|hit| {
                    Ok(OrihonEntry::Unit {
                        seq: hit.seq,
                        text: hit.excerpt,
                        origin: hit.origin,
                        recorded_at: hit
                            .recorded_at
                            .map(Rfc3339Timestamp::from_utc)
                            .transpose()
                            .map_err(storage)?,
                    })
                })
                .collect::<Result<_, Failure>>()?;
            (entries, None)
        }
        OrihonRead::Range { start, limit, .. } => {
            let count = limit.map_or(DEFAULT_ENTRIES, |n| usize::from(n.get()));
            page(archive, start, end, count, false).await?
        }
        OrihonRead::View {
            start, end: cut, ..
        } => {
            let stop = cut.map_or(end, |cut| cut.min(end));
            page(archive, start, stop, DEFAULT_ENTRIES, true).await?
        }
        OrihonRead::Unfold { level, first, .. } => (unfold(archive, level, first).await?, None),
        OrihonRead::Recent {
            limit,
            ref harness,
            ref harness_session_id,
            ..
        } => {
            let count = limit.map_or(DEFAULT_HITS, |n| usize::from(n.get()));
            let turns = orihon_pickup::recent(
                archive,
                end,
                count,
                harness.as_ref(),
                harness_session_id.as_ref(),
            )
            .await
            .map_err(storage)?;
            (oldest_first(turns)?, None)
        }
    };

    Ok(Reply::OrihonRead { entries, end, next })
}

/// Drops the oldest turns that do not fit the page.
fn oldest_first(newest_first: Vec<Entry>) -> Result<Vec<OrihonEntry>, Failure> {
    let mut bytes = 0;
    let mut entries = newest_first
        .into_iter()
        .take_while(|entry| {
            let first = bytes == 0;
            bytes += entry.text().len();
            first || bytes <= PAGE_BYTES
        })
        .map(|entry| wire(entry).map_err(storage))
        .collect::<Result<Vec<_>, _>>()?;

    entries.reverse();
    Ok(entries)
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
        entries.push(wire(entry).map_err(storage)?);
    }

    Ok((entries, (cursor < stop).then_some(cursor)))
}

/// Folds may lag behind the archive. Try narrower ones before the original unit.
async fn widest(archive: &impl Archive, first: u64, stop: u64) -> Result<Entry, Failure> {
    match orihon_fold::widest_fold(archive, first, stop)
        .await
        .map_err(storage)?
    {
        Some((_, entry)) => Ok(entry),
        None => archive.load(Key::Unit(first)).await.map_err(storage),
    }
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
        if orihon_fold::is_missing(&error) {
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
        let entry = archive.load(key).await.map_err(storage)?;
        entries.push(wire(entry).map_err(storage)?);
    }
    Ok(entries)
}
