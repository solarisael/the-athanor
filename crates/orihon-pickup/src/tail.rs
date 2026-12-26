//! Reads a book backward from its newest turn.
use anyhow::Result;
use chrono::{DateTime, Utc};
use hearth_ids::{HarnessSession, NonEmptyText, Slug};
use orihon::{Archive, Entry, Key};
use std::ops::ControlFlow::{self, Break, Continue};

/// enough: a reader looks at the newest 256 turns, like Orihon search. An import that adds more than
/// this after the last live turn hides that turn from a pickup until someone speaks again.
pub const WINDOW: u64 = 256;
/// More than the last few turns belongs to Recall and the `orihon` tool.
const TURNS: usize = 6;

/// `Break` ends the walk, and `Continue` says whether to keep the turn.
async fn walk(
    archive: &impl Archive,
    end: u64,
    limit: usize,
    judge: impl Fn(&Entry) -> ControlFlow<(), bool>,
) -> Result<Vec<Entry>> {
    let mut kept = Vec::new();

    for seq in (end.saturating_sub(WINDOW)..end).rev() {
        let entry = archive.load(Key::Unit(seq)).await?;
        let Continue(keep) = judge(&entry) else { break };

        if keep {
            kept.push(entry);
        }
        if kept.len() >= limit {
            break;
        }
    }

    Ok(kept)
}

/// The newest turns of one harness, one session, or the whole room, newest first.
pub async fn recent(
    archive: &impl Archive,
    end: u64,
    limit: usize,
    harness: Option<&Slug>,
    session: Option<&NonEmptyText<256>>,
) -> Result<Vec<Entry>> {
    walk(archive, end, limit, |entry| {
        let from =
            |wanted: Option<&str>, actual: Option<&str>| wanted.is_none() || wanted == actual;
        let origin = entry.origin();

        Continue(
            from(
                harness.map(Slug::as_str),
                origin.map(|origin| origin.harness.as_str()),
            ) && from(
                session.map(NonEmptyText::as_str),
                origin.map(|origin| origin.harness_session_id.as_str()),
            ),
        )
    })
    .await
}

/// Other sessions' turns since `caller` last spoke, newest first. A turn without an origin stays out,
/// because nobody can say whose it is.
pub async fn unheard(
    archive: &impl Archive,
    caller: Option<&HarnessSession>,
    since: DateTime<Utc>,
) -> Result<Vec<Entry>> {
    walk(archive, archive.next_seq().await?, TURNS, |entry| {
        // An import can put old turns after live ones, even in the caller's own session.
        let Some(origin) = entry.origin() else {
            return Continue(false);
        };
        if entry.said_at() <= Some(since) {
            return Continue(false);
        }
        if caller.is_some_and(|session| origin.is_from(session)) {
            return Break(());
        }
        Continue(true)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use hearth_ids::RoomKey;
    use orihon::FileArchive;

    #[tokio::test]
    async fn a_concurrent_append_stays_out_of_the_open_page() -> Result<()> {
        let root = tempfile::tempdir()?;
        let archive = FileArchive::new(root.path(), &RoomKey::parse("study")?);
        let first = Entry::new(Key::Unit(0), "first")?;
        archive.save(&first).await?;
        let end = archive.next_seq().await?;
        archive.save(&Entry::new(Key::Unit(1), "next")?).await?;

        assert_eq!(recent(&archive, end, 1, None, None).await?, [first]);
        Ok(())
    }
}
