//! The derived search table: the plan Recall gets at House scale, and its upkeep.
use std::{num::NonZeroU16, time::Instant};

use akasha::{
    Actor, Error, install,
    recall::{MemoryMatch, RankingProfile, search},
};
use hearth_ids::{NonEmptyText, OperatorKey, RoomKey};
use protocol::commands::memory::RecallQuery;
use sqlx::PgPool;

async fn schema(pool: &PgPool) -> Result<(), Error> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await?;
    sqlx::raw_sql(
        "INSERT INTO operators(operator_key,display_name) VALUES
             ('reader','Reader'),('writer','Writer');
         INSERT INTO spirits(room,spirit_name,operator_key) VALUES
             ('study','Study','reader'),('foreign','Foreign','reader');",
    )
    .execute(pool)
    .await?;
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn manual_recall_limits_are_independent_of_scoring_depth(pool: PgPool) -> Result<(), Error> {
    schema(&pool).await?;
    install(&pool).await?;
    sqlx::query(
        "INSERT INTO memories(room,operator_key,title,body)
        SELECT 'study','reader','Lamp','lantern' FROM generate_series(1,102)",
    )
    .execute(&pool)
    .await?;
    let reader = Actor {
        room: RoomKey::parse("study").unwrap(),
        operator: OperatorKey::parse("reader").unwrap(),
    };
    for (limit, count) in [(None, 12), (NonZeroU16::new(101), 101)] {
        let request = RecallQuery {
            include_neighbors: false,
            query: NonEmptyText::parse("lantern").unwrap(),
            limit,
        };
        let hits = search(&pool, &reader, &request, RankingProfile::Flat).await?;
        assert_eq!(hits.memories.len(), count);
    }
    Ok(())
}

async fn recall(pool: &PgPool, text: &str) -> Result<Vec<MemoryMatch>, Error> {
    let reader = Actor {
        room: RoomKey::parse("study").unwrap(),
        operator: OperatorKey::parse("reader").unwrap(),
    };
    let request = RecallQuery {
        include_neighbors: false,
        query: NonEmptyText::parse(text).unwrap(),
        limit: NonZeroU16::new(100),
    };

    Ok(search(pool, &reader, &request, RankingProfile::Flat)
        .await?
        .memories)
}

/// Memories holding a query term, which only the search table can report.
async fn term_hits(pool: &PgPool, text: &str) -> Result<Vec<i64>, Error> {
    let mut ids: Vec<_> = recall(pool, text)
        .await?
        .iter()
        .filter(|m| m.bm25f_score > 0.0)
        .map(|m| m.id)
        .collect();
    ids.sort_unstable();

    Ok(ids)
}

/// Reported with --nocapture, never asserted: wall time belongs to the machine.
async fn report_latency(pool: &PgPool, text: &str) -> Result<(), Error> {
    let mut samples = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        recall(pool, text).await?;
        samples.push(start.elapsed());
    }
    samples.sort_unstable();
    eprintln!(
        "recall {text:?}: median {:?}, slowest {:?}",
        samples[2], samples[4]
    );
    Ok(())
}

/// Rows that are missing, orphaned, or differ from their memory's current text.
async fn stale_rows(pool: &PgPool) -> Result<i64, Error> {
    Ok(sqlx::query_scalar(
        "SELECT count(*)
         FROM memories m FULL JOIN akasha_memory_search s ON s.memory_id = m.id
         WHERE m.id IS NULL
            OR (s.title_tokens, s.body_tokens, s.kind_tokens, s.title_len, s.body_len)
               IS DISTINCT FROM (
                   ARRAY(SELECT t FROM unnest(akasha_tokens(m.title)) WITH ORDINALITY u(t,n)
                         WHERE octet_length(t) <= 2048 ORDER BY n),
                   ARRAY(SELECT t FROM unnest(akasha_tokens(m.body)) WITH ORDINALITY u(t,n)
                         WHERE octet_length(t) <= 2048 ORDER BY n),
                   akasha_tokens(m.kind),
                   cardinality(akasha_tokens(m.title)),
                   cardinality(akasha_tokens(m.body)))",
    )
    .fetch_one(pool)
    .await?)
}

#[sqlx::test(migrations = false)]
async fn recall_reads_term_matches_through_gin_at_house_scale(pool: PgPool) -> Result<(), Error> {
    schema(&pool).await?;
    install(&pool).await?;

    // House-scale row count with short synthetic bodies. A quarter belong to another room.
    // Of the 45 that hold the rare terms, the reader may see 15.
    sqlx::query(
        "INSERT INTO memories(id,room,operator_key,kind,title,body)
         SELECT i, CASE WHEN i % 4 = 0 THEN 'foreign' ELSE 'study' END,
                CASE WHEN i % 400 = 2 THEN 'writer' ELSE 'reader' END,
                (ARRAY['memory','decision','technical'])[1 + i % 3],
                'note ' || i || ' ' || left(md5(i::text), 6),
                (SELECT string_agg('w' || left(md5((i * 1009 + j)::text), 3), ' ')
                 FROM generate_series(1,50) j)
                || CASE WHEN i % 400 IN (0,1,2) THEN ' lighthouse beacon' ELSE '' END
         FROM generate_series(1,6000) i",
    )
    .execute(&pool)
    .await?;
    // Autovacuum's work, done on time: statistics, and GIN's pending inserts merged.
    for table in [
        "VACUUM ANALYZE memories",
        "VACUUM ANALYZE akasha_memory_search",
    ] {
        sqlx::query(table).execute(&pool).await?;
    }

    let hits = recall(&pool, "lighthouse").await?;
    let mut ids: Vec<_> = hits.iter().map(|m| m.id).collect();
    ids.sort_unstable();
    assert_eq!(ids, (1..6000).step_by(400).collect::<Vec<i64>>());

    // Hidden rows would change both the document frequency and the average length.
    let (visible, matching) = (4485.0_f64, 15.0_f64);
    let average = (visible * 50.0 + matching * 2.0) / visible;
    let tf = 1.0 / (0.25 + 0.75 * 52.0 / average);
    let expected = ((visible + 1.0) / (matching + 0.5)).ln() * 2.2 * tf / (1.2 + tf);
    for hit in &hits {
        assert!(
            (hit.bm25f_score - expected).abs() < 1e-9,
            "{} scored {}, expected {expected}",
            hit.id,
            hit.bm25f_score
        );
    }

    for text in [
        "lighthouse",
        "investigate the lighthouse beacon latency on the tower",
    ] {
        let mut tx = pool.begin().await?;
        // Match the setting under which Recall plans this statement.
        sqlx::query("SET LOCAL pg_trgm.word_similarity_threshold = 0.30")
            .execute(&mut *tx)
            .await?;
        let plan = sqlx::query_scalar::<_, String>(concat!(
            "EXPLAIN (ANALYZE, BUFFERS)\n",
            include_str!("../src/recall/memories.sql")
        ))
        .bind("study")
        .bind("reader")
        .bind(text)
        .bind(12_i64)
        .bind(&[] as &[i64])
        .bind(&[] as &[f64])
        .bind(&[] as &[&str])
        .bind(1.0_f64)
        .bind(None::<f64>)
        .fetch_all(&mut *tx)
        .await?
        .join("\n");
        tx.rollback().await?;

        // The planner is left free: a forced index would hide a plan nobody gets.
        for index in ["title", "body", "kind"] {
            let scan = format!("Index Scan on akasha_memory_search_{index}_gin");
            assert!(plan.contains(&scan), "{text}: no {scan}\n{plan}");
        }

        let scan = "Index Scan on akasha_memories_title_trgm";
        assert!(plan.contains(scan), "{text}: no {scan}\n{plan}");

        eprintln!("{plan}");
        report_latency(&pool, text).await?;
    }
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn long_bodies_are_scored_only_for_top_term_matches_and_title_hits(
    pool: PgPool,
) -> Result<(), Error> {
    schema(&pool).await?;
    install(&pool).await?;

    // Every 4 KB body holds the phrase, so an unbounded body score would reach every row.
    // The newest 64 readable rows repeat it. Hidden rows repeat it more and must take no slot.
    // Memory 1 is a weak term match whose misspelled title only trigrams can find.
    sqlx::query(
        "WITH filler AS MATERIALIZED (
             SELECT string_agg(left(md5(n::text), 6), ' ' ORDER BY n) AS words
             FROM generate_series(1,6000) n
         )
         INSERT INTO memories(id,room,operator_key,title,body)
         SELECT i, CASE WHEN i > 2700 THEN 'foreign' ELSE 'study' END, 'reader',
                CASE WHEN i = 1 THEN 'Harbour lanterm' ELSE 'note ' || i END,
                left(repeat('harbor lantern ',
                            CASE WHEN i > 2700 THEN 5 WHEN i > 2636 THEN 3 ELSE 1 END)
                     || CASE WHEN i % 135 = 0 THEN 'silver compass ' ELSE '' END
                     || substr(words, 1 + 7 * (i * 37 % 5400), 4096), 4096)
         FROM filler, generate_series(1,2800) i",
    )
    .execute(&pool)
    .await?;
    for table in [
        "VACUUM ANALYZE memories",
        "VACUUM ANALYZE akasha_memory_search",
    ] {
        sqlx::query(table).execute(&pool).await?;
    }

    let hits = recall(&pool, "harbor lantern").await?;
    assert_eq!(hits.len(), 100, "unscored term matches must still return");
    assert!(hits.iter().all(|hit| hit.bm25f_score > 0.0));

    let mut scored: Vec<_> = hits
        .iter()
        .filter(|hit| hit.lexical_score > 0.0)
        .map(|hit| hit.id)
        .collect();
    scored.sort_unstable();
    let expected: Vec<i64> = std::iter::once(1).chain(2637..=2700).collect();
    assert_eq!(scored, expected);

    // The misspelled title alone scores below 1, so memory 1 proves its body was read too.
    for hit in hits.iter().filter(|hit| hit.lexical_score > 0.0) {
        assert!(
            hit.lexical_score > 0.999,
            "{} scored {}",
            hit.id,
            hit.lexical_score
        );
    }

    report_latency(&pool, "harbor lantern").await?;
    // Same 4 KB corpus, but just 20 visible matches rather than every document.
    let selective = recall(&pool, "silver compass").await?;
    assert_eq!(selective.len(), 20);
    assert!(
        selective
            .iter()
            .all(|hit| hit.id % 135 == 0 && hit.lexical_score > 0.999)
    );
    report_latency(&pool, "silver compass").await
}

#[sqlx::test(migrations = false)]
async fn install_backfills_missing_rows_and_leaves_the_rest_alone(
    pool: PgPool,
) -> Result<(), Error> {
    schema(&pool).await?;
    // An archived memory refuses every update, yet it still needs its row.
    sqlx::raw_sql(
        "INSERT INTO memories(id,room,operator_key,title,body) VALUES
             (1,'study','reader','Harbor','Low tide at noon'),
             (2,'study','reader','Meadow','Clover and ação'),
             (3,'study','reader','Archived','Harbor'),
             (4,'study','reader','...','---');
         UPDATE memories SET authority_state='archived', archived_at=now() WHERE id=3;",
    )
    .execute(&pool)
    .await?;

    install(&pool).await?;
    assert_eq!(stale_rows(&pool).await?, 0);
    assert_eq!(term_hits(&pool, "harbor").await?, [1]);
    assert_eq!(term_hits(&pool, "clover").await?, [2]);

    sqlx::query("DELETE FROM akasha_memory_search WHERE memory_id = 1")
        .execute(&pool)
        .await?;
    assert_eq!(stale_rows(&pool).await?, 1);
    assert!(term_hits(&pool, "harbor").await?.is_empty());

    // xmin changes whenever a row is rewritten.
    let versions = "SELECT array_agg(xmin::text ORDER BY memory_id)
                    FROM akasha_memory_search WHERE memory_id <> 1";
    let before: Vec<String> = sqlx::query_scalar(versions).fetch_one(&pool).await?;
    install(&pool).await?;
    let after: Vec<String> = sqlx::query_scalar(versions).fetch_one(&pool).await?;

    assert_eq!(before, after);
    assert_eq!(stale_rows(&pool).await?, 0);
    assert_eq!(term_hits(&pool, "harbor").await?, [1]);

    Ok(())
}

#[sqlx::test(migrations = false)]
async fn every_memory_change_reaches_recall(pool: PgPool) -> Result<(), Error> {
    schema(&pool).await?;
    install(&pool).await?;
    sqlx::raw_sql(
        "INSERT INTO memories(id,room,operator_key,kind,title,body) VALUES
             (1,'study','reader','memory','Harbor','Low tide'),
             (2,'study','reader','memory','Quiet','Clover');",
    )
    .execute(&pool)
    .await?;
    assert_eq!(term_hits(&pool, "harbor").await?, [1]);

    for (change, gone, found) in [
        (
            "UPDATE memories SET title='Meadow' WHERE id=1",
            "harbor",
            "meadow",
        ),
        (
            "UPDATE memories SET body='Frozen juniper' WHERE id=1",
            "tide",
            "juniper",
        ),
        (
            "UPDATE memories SET kind='technical' WHERE id=1",
            "memory",
            "technical",
        ),
    ] {
        sqlx::query(change).execute(&pool).await?;
        assert_eq!(stale_rows(&pool).await?, 0, "{change}");
        assert!(!term_hits(&pool, gone).await?.contains(&1), "{change}");
        assert_eq!(term_hits(&pool, found).await?, [1], "{change}");
    }

    // One incompressible token too long for a GIN key must not refuse the memory.
    sqlx::query(
        "UPDATE memories SET body = 'lantern '
             || (SELECT string_agg(md5(i::text),'') FROM generate_series(1,200) i)
             || ' orchard' WHERE id=2",
    )
    .execute(&pool)
    .await?;
    let lengths: (i32, i32) = sqlx::query_as(
        "SELECT cardinality(body_tokens), body_len FROM akasha_memory_search WHERE memory_id=2",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(lengths, (2, 3));
    assert_eq!(term_hits(&pool, "orchard").await?, [2]);

    sqlx::query("DELETE FROM memories WHERE id=2")
        .execute(&pool)
        .await?;
    assert_eq!(stale_rows(&pool).await?, 0);
    assert!(term_hits(&pool, "orchard").await?.is_empty());

    Ok(())
}
