use std::{cmp::Ordering, future::poll_fn, task::Poll, time::Duration};

use hearth_ids::RoomKey;
use origami::{
    Archive, Room,
    orihon::{Entry, FileArchive, Gate, Key, PgArchive, Span},
};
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
    let archive = PgArchive::new(Room {
        pool: &pool,
        key: &first,
    });
    let other = PgArchive::new(Room {
        pool: &pool,
        key: &second,
    });
    let unit = Key::Unit(0);
    let node = Key::Node(Span::new(0, 1).unwrap());
    for key in [unit, node] {
        let entry = Entry::new(
            key,
            "café'; DROP TABLE orihon_units; --\nTOKEN='fixture value'",
        )?;
        archive.save(&entry).await?;
        archive.save(&entry).await?;
        assert!(other.load(key).await.is_err());
        assert!(archive.save(&Entry::new(key, "different")?).await.is_err());
        assert_eq!(
            archive.load(key).await?.text(),
            "café'; DROP TABLE orihon_units; --\nTOKEN=[REDACTED]"
        );
    }
    let stored: (String, String) = sqlx::query_as("SELECT u.body,n.summary FROM orihon_units u JOIN orihon_nodes n USING (room) WHERE u.room=$1")
        .bind(first.as_str()).fetch_one(&pool).await?;
    assert_eq!(
        stored.0,
        "café'; DROP TABLE orihon_units; --\nTOKEN=[REDACTED]"
    );
    assert_eq!(stored.0, stored.1);
    sqlx::query(
        "INSERT INTO orihon_units(room,unit_seq,body,sha256) VALUES ($1,1,'wrong',repeat('0',64))",
    )
    .bind(first.as_str())
    .execute(&pool)
    .await?;
    assert!(
        archive
            .load(Key::Unit(1))
            .await
            .unwrap_err()
            .to_string()
            .contains("digest mismatch")
    );
    Ok(())
}

#[tokio::test]
async fn file_reopen_retains_duplicates_but_never_raw_credentials_or_corrupt_content()
-> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let room = RoomKey::parse("first-room")?;
    let archive = FileArchive::new(root.path(), &room);
    let key = Key::Unit(2);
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
            3,
            r#"{"token":90210,"secret":[1,"private"],"password":{"a":1},"safe":true}"#,
            r#"{"token":"[REDACTED]","secret":"[REDACTED]","password":"[REDACTED]","safe":true}"#,
        ),
        (
            4,
            "password: sensitive Authorization: Bearer private",
            "password: [REDACTED] Authorization: Bearer [REDACTED]",
        ),
    ] {
        let key = Key::Unit(seq);
        reopened.save(&Entry::new(key, raw)?).await?;
        assert_eq!(reopened.load(key).await?.text(), expected);
    }
    assert_eq!(reopened.load(key).await?.text(), expected);
    let path = root.path().join("first-room/unit-2");
    let stored = tokio::fs::read_to_string(&path).await?;
    assert_eq!(stored.split_once('\n').unwrap().1, expected);
    tokio::fs::write(path, format!("{stored}changed")).await?;
    assert!(reopened.load(key).await.is_err());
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
    let first = ["scope".to_owned(), "prefix".to_owned()];
    let second = ["scope".to_owned(), "prefix".to_owned(), "next".to_owned()];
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
    assert_eq!(follower.writes(), ["scope", "next"]);
    follower.served();
    assert!(gate.admit(&second, lifetime).await.writes().is_empty());
}
