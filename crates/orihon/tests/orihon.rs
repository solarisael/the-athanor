use std::{cmp::Ordering, future::poll_fn, task::Poll, time::Duration};

use hearth_ids::{NonEmptyText, RoomKey, Slug, TurnOrigin};
use orihon::{Archive, Entry, FileArchive, Gate, Key, PgArchive, Span, View};
use sqlx::PgPool;

#[sqlx::test(migrations = false)]
async fn pg_units_and_nodes_are_redacted_immutable_and_room_scoped(
    pool: PgPool,
) -> anyhow::Result<()> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(&pool)
        .await?;
    sqlx::raw_sql(
        "INSERT INTO operators(operator_key, display_name) VALUES ('operator', 'Operator');
                  INSERT INTO spirits(room, spirit_name, operator_key) VALUES
                  ('first-room', 'First', 'operator'), ('second-room', 'Second', 'operator');",
    )
    .execute(&pool)
    .await?;
    let first = RoomKey::parse("first-room")?;
    let second = RoomKey::parse("second-room")?;
    let archive = PgArchive::new(&pool, &first);
    let other = PgArchive::new(&pool, &second);
    orihon::install(&pool).await?;
    orihon::install(&pool).await?;
    let root = tempfile::tempdir()?;
    let file = FileArchive::new(root.path(), &first);
    let second_file = FileArchive::new(root.path(), &second);

    let entries = archive_tree(&archive, &other).await?;
    assert_eq!(archive_tree(&file, &second_file).await?, entries);
    let reopened = FileArchive::new(root.path(), &first);

    for entry in entries {
        assert_eq!(
            reopened.load(entry.key()).await?,
            archive.load(entry.key()).await?
        );
    }

    let stored: (String, String) = sqlx::query_as(
        "SELECT u.body,n.summary FROM orihon_units u JOIN orihon_nodes n USING (room)
         WHERE u.room=$1 AND u.unit_seq=0 AND n.level=0 AND n.start_seq=0",
    )
    .bind(first.as_str())
    .fetch_one(&pool)
    .await?;
    assert_eq!(
        stored.0,
        "café'; DROP TABLE orihon_units; --\nTOKEN=[REDACTED]"
    );
    assert_eq!(stored.0, stored.1);
    let bad = sqlx::query(
        "INSERT INTO orihon_units(room,unit_seq,body,sha256) VALUES ($1,2,'wrong',repeat('0',64))",
    )
    .bind(first.as_str())
    .execute(&pool)
    .await
    .unwrap_err();
    assert!(bad.to_string().contains("digest mismatch"));

    let bad_span = sqlx::query(
        "INSERT INTO orihon_nodes(room,level,start_seq,end_seq,summary,sha256)
         VALUES ($1,1,1,2,'misaligned',repeat('0',64))",
    )
    .bind(first.as_str())
    .execute(&pool)
    .await
    .unwrap_err();
    assert!(bad_span.to_string().contains("invalid Orihon span"));

    for depth in [-1i16, 63, 64] {
        let error = sqlx::query("SELECT orihon_source($1,$2,0,0)")
            .bind(first.as_str())
            .bind(depth)
            .execute(&pool)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("invalid Orihon depth"));
    }
    sqlx::query("UPDATE spirits SET status='retired', retired_at=now() WHERE room=$1")
        .bind(first.as_str())
        .execute(&pool)
        .await?;
    assert!(
        archive
            .save(&Entry::new(Key::Unit(2), "late")?)
            .await
            .is_err()
    );
    assert!(
        archive
            .save(&archive.load(Key::Unit(0)).await?)
            .await
            .is_err()
    );
    assert_eq!(archive.next_seq().await?, 2);

    // Simulate damaged storage after installation, not a supported write path.
    sqlx::raw_sql("ALTER TABLE orihon_units DISABLE TRIGGER orihon_unit_source;
        INSERT INTO orihon_units(room,unit_seq,body,sha256) VALUES ('first-room',2,'wrong',repeat('0',64))")
        .execute(&pool).await?;
    assert!(
        archive
            .load(Key::Unit(2))
            .await
            .unwrap_err()
            .to_string()
            .contains("digest mismatch")
    );

    Ok(())
}

async fn archive_tree(store: &impl Archive, other: &impl Archive) -> anyhow::Result<[Entry; 5]> {
    let raw = "café'; DROP TABLE orihon_units; --\nTOKEN='fixture value'";
    let unit = Entry::new(Key::Unit(0), raw)?;
    let next = Entry::new(Key::Unit(1), "next")?;
    let first = Entry::leaf(&unit, raw)?;
    let second = Entry::leaf(&next, "right")?;
    let parent = Entry::branch(&first, &second, "both")?;
    let wrong = Entry::new(unit.key(), "different")?;
    let stale = Entry::leaf(&wrong, raw)?;

    assert!(store.save(&next).await.is_err());
    assert!(store.save(&first).await.is_err());
    store.save(&unit).await?;
    assert!(store.save(&wrong).await.is_err());
    assert!(store.save(&stale).await.is_err());
    store.save(&next).await?;
    store.save(&first).await?;
    assert!(store.save(&parent).await.is_err());
    store.save(&second).await?;
    assert!(Entry::branch(&second, &first, "reversed").is_err());
    assert!(
        store
            .save(&Entry::branch(&stale, &second, "both")?)
            .await
            .is_err()
    );
    store.save(&parent).await?;
    assert!(
        store
            .save(&Entry::branch(&first, &second, "changed")?)
            .await
            .is_err()
    );

    let entries = [unit, next, first, second, parent];
    for entry in &entries {
        store.save(entry).await?;
        assert_eq!(store.load(entry.key()).await?, *entry);
        assert!(other.load(entry.key()).await.is_err());
    }

    assert!(other.save(&entries[2]).await.is_err());
    assert_eq!(store.next_seq().await?, 2);
    assert_eq!(other.next_seq().await?, 0);
    assert_eq!(store.load_range(0..2).await?, entries[..2]);
    assert!(store.load_range(1..3).await.is_err());
    Ok(entries)
}

#[tokio::test]
async fn file_reopen_retains_duplicates_but_never_raw_credentials_or_corrupt_content()
-> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let room = RoomKey::parse("first-room")?;
    let archive = FileArchive::new(root.path(), &room);
    let key = Key::Unit(0);
    let raw =
        r#"{ "pass\u0077ord" : "first secret", "dup":2, "dup":3, "password":"second secret" }"#;
    let expected =
        r#"{ "pass\u0077ord" : "[REDACTED]", "dup":2, "dup":3, "password":"[REDACTED]" }"#;
    let entry = Entry::new(key, raw)?;
    let conflicting = Entry::new(key, "alternate")?;
    archive.save(&entry).await?;
    assert!(archive.save(&conflicting).await.is_err());
    drop(archive);
    let reopened = FileArchive::new(root.path(), &room);
    for (seq, raw, expected) in [
        (
            1,
            r#"{"token":90210,"secret":[1,"private"],"password":{"a":1},"safe":true}"#,
            r#"{"token":"[REDACTED]","secret":"[REDACTED]","password":"[REDACTED]","safe":true}"#,
        ),
        (
            2,
            "password: \"sensitive\" Authorization: Bearer private",
            "password: [REDACTED] Authorization: Bearer [REDACTED]",
        ),
    ] {
        let key = Key::Unit(seq);
        reopened.save(&Entry::new(key, raw)?).await?;
        assert_eq!(reopened.load(key).await?.text(), expected);
    }
    assert_eq!(reopened.load(key).await?.text(), expected);
    let path = root.path().join("first-room/unit-0");
    let stored = tokio::fs::read_to_string(&path).await?;
    assert_eq!(stored.split_once('\n').unwrap().1, expected);
    tokio::fs::copy(&path, root.path().join("first-room/unit-1")).await?;
    assert!(reopened.load(Key::Unit(1)).await.is_err());
    tokio::fs::write(path, format!("{stored}changed")).await?;
    assert!(reopened.load(key).await.is_err());
    Ok(())
}

#[test]
fn damaged_utf16_does_not_hide_credentials_or_change_unrelated_evidence() -> anyhow::Result<()> {
    let raw = r#"{"bad":"\ud800","text":"\ud83d\ude00 \ud800 \\ud800 DB_PASSWORD=hunter2"}"#;
    let entry = Entry::new(Key::Unit(0), raw)?;
    assert_eq!(
        entry.text(),
        "{\"bad\":\"\\ud800\",\"text\":\"\u{1f600} \u{fffd} \\\\ud800 DB_PASSWORD=[REDACTED]\"}"
    );
    assert_eq!(Entry::new(entry.key(), entry.text())?, entry);
    Ok(())
}
#[test]
fn fold_order_is_exact_at_large_sequence_numbers() {
    let broad = Span::new(0, 62).unwrap();
    let [left, leafward] = broad.children().unwrap();
    assert_eq!(left.sibling(), leafward);
    assert_eq!(leafward.parent(), Some(broad));
    let current = i64::MAX as u64;
    assert_eq!(broad.compare_age(left, current), Some(Ordering::Less));
    let leaf = Span::new(current, 0).unwrap();
    assert_eq!(leaf.last(), current);
    assert_eq!(leaf.compare_age(broad, current), Some(Ordering::Less));
    assert_eq!(leaf.compare_age(broad, current - 1), None);
    assert!(Span::new(1, 62).is_none());
    assert!(Span::new(0, 63).is_none());
    assert!(Span::new(u64::MAX, 0).is_none());
}

#[tokio::test]
async fn cancelling_a_writer_releases_overlapping_admission_without_marking_it_fresh() {
    let gate = Gate::default();
    let first = Gate::chain("scope", &["prefix".into()]);
    let second = Gate::chain("scope", &["prefix".into(), "next".into()]);
    let lifetime = Duration::from_secs(60);
    let writer = gate.admit(&first, lifetime).await;
    let mut follower = Box::pin(gate.admit(&second, lifetime));
    poll_fn(|cx| {
        assert!(follower.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    drop(writer);
    let follower = tokio::time::timeout(Duration::from_secs(1), follower)
        .await
        .unwrap();
    assert_eq!(follower.writes(), [second[0].as_str(), second[2].as_str()]);
    follower.served();
    assert!(gate.admit(&second, lifetime).await.writes().is_empty());

    let changed = Gate::chain("scope", &["other".into(), "next".into()]);
    assert_eq!(
        gate.admit(&changed, lifetime).await.writes(),
        [changed[2].as_str()]
    );
    assert_eq!(
        gate.admit(&second, Duration::ZERO).await.writes(),
        [second[0].as_str(), second[2].as_str()]
    );
}

#[test]
fn code_is_not_an_assignment_of_credentials() -> anyhow::Result<()> {
    let code = "if (accessToken === undefined) return; const refreshToken = await getRefreshToken(); const getToken = () => x; token: string; pub password: String,";
    let entry = Entry::new(
        Key::Unit(0),
        &format!("{code} DB_PASSWORD=value Bearer abcdefghijklmnop"),
    )?;
    assert_eq!(
        entry.text(),
        format!("{code} DB_PASSWORD=[REDACTED] Bearer [REDACTED]")
    );
    Ok(())
}

#[tokio::test]
async fn unrelated_short_lifetime_does_not_evict_a_served_prefix() {
    let a = Gate::chain("ab", &["c".into()]);
    let b = Gate::chain("a", &["bc".into()]);
    assert_ne!(a[1], b[1]);
    let gate = Gate::default();
    let ttl = Duration::from_secs(60);
    gate.admit(&a, ttl).await.served();
    gate.admit(&b, Duration::ZERO).await.served();
    assert!(gate.admit(&a, ttl).await.writes().is_empty());
    assert_eq!(gate.admit(&b, ttl).await.writes().len(), 2);
}

#[tokio::test]
async fn oversized_bodies_fail_before_redaction_or_file_digest() -> anyhow::Result<()> {
    let key = Key::Unit(0);
    let raw = format!("TOKEN={}", "x".repeat(orihon::MAX_BODY_BYTES));
    assert!(Entry::new(key, &raw).is_err());
    let root = tempfile::tempdir()?;
    let archive = FileArchive::new(root.path(), &RoomKey::parse("test-room")?);
    archive.save(&Entry::new(key, "ok")?).await?;
    let path = root.path().join("test-room/unit-0");
    let stored = tokio::fs::read_to_string(&path).await?;
    tokio::fs::write(path, format!("{stored}{raw}")).await?;
    assert!(
        archive
            .load(key)
            .await
            .unwrap_err()
            .to_string()
            .contains("body too large")
    );
    Ok(())
}

#[test]
fn missing_parent_keeps_compaction_live_and_cut_excludes_future_evidence() -> anyhow::Result<()> {
    use hearth::machines::orihon::OrihonViewMode::*;
    let left = Entry::leaf(&Entry::new(Key::Unit(0), "a")?, "left")?;
    let right = Entry::leaf(&Entry::new(Key::Unit(1), "b")?, "right")?;
    let parent = Entry::branch(&left, &right, "both")?;
    let mut view = View::new("book".into());
    assert!(view.add(right.clone()).is_err());
    view.add(left)?;
    view.add(right)?;
    assert_eq!(view.merge_down(10, 5)?.len(), 1);
    assert_eq!(view.mode(), Compacting);
    assert!(view.merge_down(10, 5)?.is_empty());
    view.add(parent)?;
    assert_eq!(view.merge_down(12, 5)?.len(), 1);
    assert_eq!(view.mode(), Growing);
    assert_eq!(view.render(1)?, "left\n");
    assert_eq!(view.render(2)?, "both\n");
    assert!(view.cut(3).is_err());
    Ok(())
}

#[test]
fn bare_provider_secrets_are_redacted() {
    let raw = "bare sk-proj-AAAABBBBCCCCDDDDEEEE11112222 and ghp_1234567890abcdefghijklmnopqrstuvwxyz and github_pat_11ABCDEFGH_0123456789abcdef and AKIAIOSFODNN7EXAMPLE and xoxb-1234567890-abcdef12345 and AIzaSyD-1234567890abcdef1234567890abcde";
    let entry = Entry::new(Key::Unit(0), raw).expect("entry");
    for leak in [
        "AAAABBBB",
        "1234567890abcdef",
        "11ABCDEFGH",
        "AKIAIOSFODNN7EXAMPLE",
        "xoxb-",
        "AIzaSyD",
    ] {
        assert!(
            !entry.text().contains(leak),
            "leaked {leak} in {}",
            entry.text()
        );
    }
}

fn turn_origin(session: &str, turn: &str) -> anyhow::Result<TurnOrigin> {
    Ok(TurnOrigin {
        harness: Slug::parse("antigravity")?,
        harness_session_id: NonEmptyText::parse(session)?,
        source_turn_id: Some(NonEmptyText::parse(turn)?),
        model: None,
        said_at: None,
    })
}

#[tokio::test]
async fn a_crash_between_origin_and_page_neither_blocks_nor_mislabels_the_next_turn()
-> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let archive = FileArchive::new(root.path(), &RoomKey::parse("first-room")?);
    let page = |seq, text: &str, origin: &TurnOrigin| -> anyhow::Result<Entry> {
        Ok(Entry::new(Key::Unit(seq), text)?.said_by(Some(origin.clone())))
    };
    let (kept, lost, next) = (
        turn_origin("one", "one:1")?,
        turn_origin("one", "one:2")?,
        turn_origin("two", "two:1")?,
    );
    let find = |origin: &TurnOrigin| {
        let (harness, turn) = (origin.harness.clone(), origin.source_turn_id.clone());
        let archive = &archive;
        async move { archive.find_turn(&harness, &turn.expect("a turn ID")).await }
    };
    archive.save(&page(0, "first", &kept)?).await?;
    archive.save(&page(1, "lost", &lost)?).await?;
    let book = root.path().join("first-room");
    tokio::fs::remove_file(book.join("unit-1")).await?;

    // The Host stopped after it wrote the origin. The turn is not stored, so a retry may store it.
    assert_eq!(find(&kept).await?, Some(0));
    assert_eq!(find(&lost).await?, None);
    assert_eq!(archive.next_seq().await?, 1);

    // Another turn takes the place with the exact same text but no origin of its own.
    archive.save(&Entry::new(Key::Unit(1), "lost")?).await?;
    assert_eq!(archive.load(Key::Unit(1)).await?.origin(), None);
    assert_eq!(find(&lost).await?, None);
    archive.save(&page(2, "lost", &lost)?).await?;
    archive.save(&page(3, "next", &next)?).await?;
    assert_eq!((find(&lost).await?, find(&next).await?), (Some(2), Some(3)));

    // A retry of a stored page cannot give it another speaker.
    assert!(archive.save(&page(3, "next", &kept)?).await.is_err());
    assert_eq!(archive.load(Key::Unit(3)).await?.origin(), Some(&next));

    // The page file itself has not changed, so a Host from before provenance still reads the book.
    let stored = tokio::fs::read_to_string(book.join("unit-3")).await?;
    let (header, body) = stored.split_once('\n').expect("a header");
    let (address, _, source): (String, String, Option<String>) = serde_json::from_str(header)?;
    assert_eq!(
        (address.as_str(), source, body),
        ("first-room/unit-3", None, "next")
    );
    Ok(())
}
