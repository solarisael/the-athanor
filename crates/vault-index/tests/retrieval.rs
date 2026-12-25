use std::{fs, io};
use tempfile::tempdir;
use vault_index::{MAX_FILE_BYTES, search};

#[test]
fn compounds_gate_decoys_and_phrases_break_equal_frequency_ties() -> io::Result<()> {
    let root = tempdir()?;
    let dir = root.path();
    fs::write(dir.join("z.md"), "# Café\n## Marsh-12\nNorth star")?;
    fs::write(dir.join("a.markdown"), "# Café\n## Marsh-12\nstar North")?;
    fs::write(dir.join("b.md"), "# Café\n## Marsh 12\nNorth star")?;

    let ranked = search(dir, "marsh-12 \"North star\"", 10)?;
    assert_eq!(ranked.hits.len(), 2);
    assert_eq!(ranked.hits[0].id, "z.md");
    assert!(ranked.hits[0].score > ranked.hits[1].score);
    let tied = search(dir, "marsh-12", 1)?;
    assert_eq!(tied.hits.len(), 1);
    assert_eq!(tied.hits[0].id, "a.markdown");
    assert_eq!(search(dir, "cafe", 3)?.hits.len(), 3);
    Ok(())
}

#[test]
fn rare_terms_outrank_repeated_common_words_without_phrase_matches() -> io::Result<()> {
    let root = tempdir()?;
    for i in 0..6 {
        fs::write(root.path().join(format!("{i}.txt")), "field ".repeat(30))?;
    }
    fs::write(root.path().join("rare.txt"), "meteor")?;
    fs::write(
        root.path().join("long.txt"),
        format!("meteor {}", "filler ".repeat(60)),
    )?;
    let hits = search(root.path(), "field meteor", 8)?.hits;
    assert_eq!(hits[0].id, "rare.txt");
    assert_eq!(hits[1].id, "long.txt");
    assert!(hits[0].score > hits[1].score);
    Ok(())
}

#[test]
fn heading_outweighs_body_and_search_sees_subsequent_edits() -> io::Result<()> {
    let root = tempdir()?;
    let dir = root.path();
    fs::write(dir.join("a.txt"), "mercury mercury")?;
    fs::write(
        dir.join("z.md"),
        "# Notes\n## Mercury\nplanet\n## Ocean\nwater",
    )?;
    let hits = search(dir, "mercury missing", 10)?.hits;
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].excerpt, "planet");
    fs::write(dir.join("z.md"), "no planets")?;
    assert_eq!(search(dir, "mercury", 10)?.hits[0].id, "a.txt");
    Ok(())
}

#[test]
fn malformed_records_warn_without_discarding_valid_neighbours() -> io::Result<()> {
    let root = tempdir()?;
    let dir = root.path();
    fs::write(dir.join("broken.json"), "{orbit")?;
    fs::write(
        dir.join("events.jsonl"),
        "bad\n\n{\"owner\":\"orbit\"}\n{orbit",
    )?;
    fs::write(
        dir.join("map.json"),
        r#"{"a/b":{"~tag":["orbit"]},"hidden":"elsewhere"}"#,
    )?;

    let result = search(dir, "orbit", 10)?;
    assert_eq!(result.hits.len(), 2);
    assert!(
        result
            .hits
            .iter()
            .any(|hit| hit.excerpt == "line:3/owner: orbit")
    );
    assert!(
        result
            .hits
            .iter()
            .any(|hit| hit.excerpt == "/a~1b/~0tag/0: orbit")
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("broken.json: skipped malformed JSON"))
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("events.jsonl: skipped 2 malformed JSONL"))
    );
    Ok(())
}

#[test]
fn ignored_internal_and_oversized_sources_never_rank() -> io::Result<()> {
    let root = tempdir()?;
    let dir = root.path();
    fs::write(dir.join(".gitignore"), "ignored.*\n")?;
    for file in [
        "ignored.txt",
        "content.csv",
        "client.credentials.json",
        ".env.md",
        "sample.MD",
    ] {
        fs::write(dir.join(file), "\"beacon\"")?;
    }
    for folder in [".internal", ".git", "target", "node_modules"] {
        fs::create_dir(dir.join(folder))?;
        fs::write(dir.join(folder).join("data.jsonl"), "\"beacon\"")?;
    }
    fs::write(
        dir.join("huge.txt"),
        format!("beacon {}", "x".repeat(MAX_FILE_BYTES)),
    )?;
    let result = search(dir, "beacon", 20)?;
    assert_eq!(result.hits.len(), 1);
    assert_eq!(result.hits[0].id, "sample.MD");
    assert!(result.warnings.iter().any(|w| w.contains("huge.txt")));
    Ok(())
}

#[cfg(any(unix, windows))]
#[test]
fn external_hard_link_is_refused_without_hiding_local_notes() -> io::Result<()> {
    let root = tempdir()?;
    let room = root.path().join("room");
    let outside = root.path().join("outside.md");
    fs::create_dir(&room)?;
    fs::write(&outside, "amber")?;
    fs::hard_link(outside, room.join("linked.md"))?;
    fs::write(room.join("local.md"), "amber")?;

    let result = search(&room, "amber", 10)?;
    assert_eq!(result.hits.len(), 1);
    assert_eq!(result.hits[0].id, "local.md");
    assert_eq!(result.warnings, ["linked.md: refused shared file"]);
    Ok(())
}

#[cfg(unix)]
#[test]
fn file_directory_and_ancestor_links_are_refused_and_room_descriptor_stays_pinned() -> io::Result<()>
{
    use std::os::unix::fs::symlink;
    let root = tempdir()?;
    let room = root.path().join("room");
    let outside = root.path().join("outside");
    fs::create_dir(&room)?;
    fs::create_dir(&outside)?;
    fs::write(room.join("safe.md"), "amber")?;
    fs::write(outside.join("other.md"), "amber")?;
    symlink(&outside, room.join("link"))?;
    symlink(outside.join("other.md"), room.join("copy.md"))?;
    let pinned = fs::File::open(&room)?;
    fs::rename(&room, root.path().join("old"))?;
    symlink(root.path(), &room)?;

    let result = vault_index::search_dir(&pinned, "amber", 10)?;
    assert_eq!(result.hits.len(), 1);
    assert_eq!(result.hits[0].id, "safe.md");
    assert_eq!(
        result
            .warnings
            .iter()
            .filter(|w| w.contains("refused symbolic link"))
            .count(),
        2
    );
    let refused = search(&room.join("outside"), "amber", 10)?;
    assert!(refused.hits.is_empty());
    assert!(refused.warnings[0].contains("symbolic link"));
    Ok(())
}
