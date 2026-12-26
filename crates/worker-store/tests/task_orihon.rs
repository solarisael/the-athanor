use anyhow::Result;
use hearth_ids::RoomKey;
use orihon::{Archive, Entry, Key, Span};
use orihon_fold::Turn;
use sqlx::PgPool;
use std::{collections::BTreeSet, sync::Arc, time::Duration};
use tokio::{sync::Barrier, task::JoinSet, time::timeout};
use worker_store::task_orihon::{TaskArchive, record, sweep_expired, view};

fn said(text: &str) -> Turn<'_> {
    Turn { text, origin: None }
}

async fn install(pool: &PgPool) -> Result<RoomKey> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await?;
    worker_store::install(pool).await?;
    sqlx::raw_sql(
        "INSERT INTO operators(operator_key,display_name) VALUES ('reader','Reader');
         INSERT INTO spirits(room,operator_key,spirit_name) VALUES ('north','reader','North')",
    )
    .execute(pool)
    .await?;
    Ok(RoomKey::parse("north")?)
}

#[sqlx::test(migrations = false)]
async fn fold_sources_and_failed_writes(pool: PgPool) -> Result<()> {
    let room = install(&pool).await?;
    let book = TaskArchive::new(&pool, &room, "job");
    for i in 0..8 {
        record(&pool, &room, "job", said(&format!("turn {i}")), 0, Some(true)).await?;
    }
    for level in 0..=3 {
        let key = Key::Node(Span::new(0, level).unwrap());
        assert_eq!(book.load(key).await?.key(), key);
    }
    let other = Entry::new(Key::Unit(0), "collision")?;
    assert!(TaskArchive::new(&pool, &room, "job").with_retain(Some(false)).save(&other).await.is_err());
    assert!(sqlx::query_scalar::<_, bool>("SELECT retained FROM worker_orihon_books").fetch_one(&pool).await?);

    sqlx::query("UPDATE worker_orihon_nodes SET sha256=repeat('0',64) WHERE level=1 AND start_seq=2")
        .execute(&pool).await?;
    assert!(book.load(Key::Node(Span::new(0, 2).unwrap())).await.is_err());
    sqlx::query("DELETE FROM worker_orihon_nodes WHERE level=0 AND start_seq=5")
        .execute(&pool).await?;
    assert!(book.load(Key::Node(Span::new(4, 1).unwrap())).await.is_err());
    sqlx::query("UPDATE worker_orihon_units SET body='changed' WHERE unit_seq=6")
        .execute(&pool).await?;
    assert!(book.load(Key::Node(Span::new(6, 0).unwrap())).await.is_err());
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn competing_appends_folds_and_sweeps_share_one_book_lock(pool: PgPool) -> Result<()> {
    let room = install(&pool).await?;
    record(&pool, &room, "job", said("opening"), 20, None).await?;
    sqlx::query("UPDATE worker_orihon_books SET expires_at=now()-interval '1 hour'")
        .execute(&pool).await?;
    view(&pool, &room, "job", 16384, 8192, 8).await?;
    assert!(sqlx::query_scalar::<_, bool>("SELECT expires_at < now() FROM worker_orihon_books")
        .fetch_one(&pool).await?);
    let archive = TaskArchive::new(&pool, &room, "job");
    let snapshot = archive.snapshot().await?;
    let barrier = Arc::new(Barrier::new(33));
    let mut writers = JoinSet::new();
    for i in 0..32 {
        let (pool, room, gate) = (pool.clone(), room.clone(), barrier.clone());
        writers.spawn(async move {
            gate.wait().await;
            let text = format!("writer {i}");
            let receipt = record(&pool, &room, "job", said(&text), 20, None).await?;
            Ok::<_, anyhow::Error>((receipt.seq, text))
        });
    }
    // Reserve the sweeper's connection before the waiting writers fill the small test pool.
    let sweeper = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with((*pool.connect_options()).clone()).await?;
    barrier.wait().await;
    assert_eq!(timeout(Duration::from_secs(2), sweep_expired(&sweeper, &room)).await??, 0);
    assert_eq!(snapshot.load(Key::Unit(0)).await?.text(), "opening");
    drop(snapshot);
    let mut done = BTreeSet::new();
    while let Some(reply) = timeout(Duration::from_secs(5), writers.join_next()).await? {
        let (seq, text) = reply??;
        assert!(done.insert(seq));
        let stored = TaskArchive::new(&pool, &room, "job").load(Key::Unit(seq)).await?;
        assert_eq!(stored.text(), text);
    }
    assert_eq!(done, (1..=32).collect());
    let folded = view(&pool, &room, "job", 16384, 8192, 8).await?;
    assert_eq!((folded.end, folded.cut), (33, 24));
    assert!(folded.prefix.contains("opening"));
    assert_eq!(sweep_expired(&sweeper, &room).await?, 0);
    Ok(())
}
