//! Damage, hostile text and size limits. The 60-turn run in `crates/dispatch/tests` covers
//! the ordinary lifecycle on both backends.
use std::{
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

use anyhow::Result;
use hearth::machines::orihon::OrihonMode;
use hearth_ids::{NonEmptyText, RoomKey, Slug};
use orihon::{Archive, Entry, FileArchive, Key, Span};
use orihon_fold::{
    Condenser, ExtractiveCondenser, MAX_SUMMARY_BYTES, Refusal, Turn, fold_view, is_missing,
    record_unit, search_units, sync_folds,
};

#[tokio::test]
async fn recording_into_a_folded_book_does_not_read_the_whole_book() -> Result<()> {
    let root = tempfile::tempdir()?;
    let files = book(root.path())?;

    for seq in 0..64 {
        record(&files, OrihonMode::Log, &format!("turn {seq}")).await?;
    }
    sync_folds(&files, &ExtractiveCondenser).await?;

    let counted = Counted {
        files: &files,
        loads: AtomicU64::new(0),
    };
    record(&counted, OrihonMode::Fold, "one more").await?;

    let loads = counted.loads.into_inner();
    assert!(loads < 16, "{loads} loads to add one turn to 64");
    Ok(())
}

#[tokio::test]
async fn missing_folds_are_rebuilt_but_damaged_folds_stop_the_sync() -> Result<()> {
    let root = tempfile::tempdir()?;
    let files = book(root.path())?;

    for seq in 0..4 {
        record(&files, OrihonMode::Fold, &format!("turn {seq}")).await?;
    }
    let whole = files.load(node(0, 2)).await?;
    let room = root.path().join("test-room");

    tokio::fs::remove_file(room.join("node-1-0")).await?;
    sync_folds(&files, &ExtractiveCondenser).await?;
    assert_eq!(files.load(node(0, 2)).await?, whole);

    let path = room.join("node-2-0");
    let damaged = tokio::fs::read_to_string(&path).await? + "changed";
    tokio::fs::write(&path, &damaged).await?;
    assert!(sync_folds(&files, &ExtractiveCondenser).await.is_err());
    assert_eq!(tokio::fs::read_to_string(&path).await?, damaged);
    Ok(())
}

#[tokio::test]
async fn an_oversized_tail_is_refused_before_anything_is_folded() -> Result<()> {
    let root = tempfile::tempdir()?;
    let files = book(root.path())?;
    let largest = "a ".repeat(orihon::MAX_BODY_BYTES / 2);

    record(&files, OrihonMode::Log, &largest).await?;
    assert_eq!(fold_view(&files, "room", 10, 5, 2).await?.tail.len(), 1);

    record(&files, OrihonMode::Log, "one more").await?;
    let refused = fold_view(&files, "room", 10, 5, 2).await.unwrap_err();
    assert_eq!(refused.downcast_ref(), Some(&Refusal::TailTooLarge));
    assert!(is_missing(&files.load(node(1, 0)).await.unwrap_err()));

    assert!(fold_view(&files, "room", 5, 10, 1).await.is_err());
    assert!(fold_view(&files, "room", 10, 5, 0).await.is_err());
    Ok(())
}

/// A fold is immutable, so one that cannot be loaded again would block its room for good.
#[tokio::test]
async fn hostile_turns_and_condensers_still_store_short_readable_folds() -> Result<()> {
    let turns = [
        " \n ".to_owned(),
        "記憶".repeat(2000),
        "TOKEN=abc ".repeat(300),
        "Authorization: Bearer\nabcdef\n".repeat(60),
        format!("```\n{}\n```", "| a | b |\n".repeat(200)),
        "Fixed it. ".repeat(400),
        "{\"password\":\"x\",\"note\":\"y\"}".repeat(80),
        "last".to_owned(),
    ];

    let root = tempfile::tempdir()?;
    let extracted = FileArchive::new(root.path(), &RoomKey::parse("extracted")?);
    let rambled = FileArchive::new(root.path(), &RoomKey::parse("rambled")?);

    for turn in &turns {
        record(&extracted, OrihonMode::Fold, turn).await?;
        record_unit(&rambled, OrihonMode::Fold, said(turn), &Rambler).await?;
    }

    for level in 0..4u8 {
        for index in 0..8u64 >> level {
            for archive in [&extracted, &rambled] {
                let fold = archive.load(node(index << level, level)).await?;
                assert!(fold.text().len() <= MAX_SUMMARY_BYTES);
                assert_eq!(fold.text().lines().count(), 1);
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_summary_that_becomes_json_when_cut_still_fits_the_cap() -> Result<()> {
    let root = tempfile::tempdir()?;
    let files = book(root.path())?;

    for turn in ["first", "second"] {
        record_unit(&files, OrihonMode::Fold, said(turn), &JsonAfterCut).await?;
    }

    for key in [node(0, 0), node(1, 0), node(0, 1)] {
        let fold = files.load(key).await?;
        let text = fold.text();

        assert!(text.len() <= MAX_SUMMARY_BYTES, "{} bytes", text.len());
        assert!(text.contains("[REDACTED]"), "{text}");
        assert!(!text.contains("\"token\":1"), "{text}");
    }
    Ok(())
}

#[tokio::test]
async fn search_folds_accents_and_shows_a_match_buried_in_a_long_turn() -> Result<()> {
    let root = tempfile::tempdir()?;
    let files = book(root.path())?;
    let buried = format!("{}lighthouse decisão stands", "wave ".repeat(2000));

    for turn in [buried.as_str(), "start here", "what did you say about that"] {
        record(&files, OrihonMode::Log, turn).await?;
    }

    let hits = search_units(&files, "qual foi a DECISAO?", 5).await?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].seq, 0);
    assert!(hits[0].excerpt.contains("lighthouse decisão"));

    // These words are in the archive, inside "start" and as filler.
    for query in ["art", "what did you say about that"] {
        assert_eq!(search_units(&files, query, 5).await?, [], "{query}");
    }
    Ok(())
}

/// Ignores the length and single-line rules.
struct Rambler;

impl Condenser for Rambler {
    async fn leaf(&self, unit: &str) -> Result<String> {
        Ok(format!("line\n{unit}\n").repeat(3))
    }

    async fn branch(&self, left: &str, right: &str) -> Result<String> {
        Ok(format!("{left}\n{right}\n").repeat(3))
    }
}

/// Masking the assignments pushes the line over the cap. The next cut falls at the only
/// space and leaves bare JSON, whose numeric tokens then grow into masks.
struct JsonAfterCut;

impl JsonAfterCut {
    fn summary() -> String {
        let json = format!("{{{}\"token\":10}}", "\"token\":1,".repeat(42));
        format!("{json} {}", ["TOKEN=a"; 6].join(","))
    }
}

impl Condenser for JsonAfterCut {
    async fn leaf(&self, _unit: &str) -> Result<String> {
        Ok(Self::summary())
    }

    async fn branch(&self, _left: &str, _right: &str) -> Result<String> {
        Ok(Self::summary())
    }
}

struct Counted<'a> {
    files: &'a FileArchive,
    loads: AtomicU64,
}

impl Archive for Counted<'_> {
    async fn save(&self, entry: &Entry) -> Result<()> {
        self.files.save(entry).await
    }

    async fn load(&self, key: Key) -> Result<Entry> {
        self.loads.fetch_add(1, Ordering::Relaxed);
        self.files.load(key).await
    }

    async fn next_seq(&self) -> Result<u64> {
        self.files.next_seq().await
    }

    async fn find_turn(&self, harness: &Slug, turn: &NonEmptyText<256>) -> Result<Option<u64>> {
        self.files.find_turn(harness, turn).await
    }
}

fn book(root: &Path) -> Result<FileArchive> {
    Ok(FileArchive::new(root, &RoomKey::parse("test-room")?))
}

fn node(first: u64, level: u8) -> Key {
    Key::Node(Span::new(first, level).unwrap())
}

fn said(text: &str) -> Turn<'_> {
    Turn { text, origin: None }
}

async fn record(archive: &impl Archive, mode: OrihonMode, text: &str) -> Result<()> {
    record_unit(archive, mode, said(text), &ExtractiveCondenser).await?;
    Ok(())
}
