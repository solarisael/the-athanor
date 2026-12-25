use std::{
    num::{NonZeroU16, NonZeroUsize},
    time::Duration,
};

use akasha::{
    Actor, EmbedClient, EmbeddingProvider, Error, install,
    recall::{RankingProfile, search, search_semantic},
    remember,
};
use hearth_ids::{NonEmptyText, OperatorKey, RoomKey, UnitFraction, VisibilityScope};
use protocol::commands::memory::{RecallQuery, RememberWrite};
use sqlx::PgPool;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    time::timeout,
};

async fn seed(pool: &PgPool) -> Result<(), Error> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await?;
    install(pool).await?;
    sqlx::raw_sql("INSERT INTO units (unit_key,path,label) VALUES ('root','root','Root'),('child','root.child','Child'),('outsider','other','Other');
        INSERT INTO operators (operator_key,display_name,unit_key,elevation) VALUES
        ('reader','Reader','root',5),('writer','Writer','child',1),('outsider','Outsider','outsider',9);
        INSERT INTO spirits (room,spirit_name,operator_key) VALUES ('study','Study','reader'),('foreign','Foreign','reader');")
        .execute(pool).await?;
    Ok(())
}

fn actor(room: &str, operator: &str) -> Actor {
    Actor {
        room: RoomKey::parse(room).unwrap(),
        operator: OperatorKey::parse(operator).unwrap(),
    }
}

fn query(text: &str) -> RecallQuery {
    RecallQuery {
        query: NonEmptyText::parse(text).unwrap(),
        limit: None,
    }
}

#[sqlx::test(migrations = false)]
async fn scope_and_authority_precede_profile_and_limit(pool: PgPool) -> Result<(), Error> {
    seed(&pool).await?;
    sqlx::raw_sql(
        "INSERT INTO memories(room,operator_key,scope,min_elevation,kind,title,body) VALUES
        ('study','reader','private',NULL,'memory','Reader private','periwinkle'),
        ('study','writer','private',NULL,'decision','Writer private','periwinkle'),
        ('study','writer','up',5,'technical','Allowed upward','periwinkle'),
        ('study','writer','up',6,'technical','Too little elevation','periwinkle'),
        ('study','outsider','up',0,'technical','Outside hierarchy','periwinkle'),
        ('study','writer','company',NULL,'memory','Archived','periwinkle'),
        ('foreign','reader','company',NULL,'decision','Foreign room','periwinkle');
        UPDATE memories SET authority_state='archived', archived_at=now() WHERE title='Archived';
        INSERT INTO named_entities(owner,subject,scope,term_key,entity_type,summary) VALUES
        ('house',NULL,'company','Periwinkle','person','Exact commons'),
        ('study',NULL,'company','Periwinkles','project','Related local'),
        ('foreign',NULL,'company','Periwinkle','project','Foreign canon'),
        ('study','writer','private','Periwinkle','project','Writer canon');",
    )
    .execute(&pool)
    .await?;

    let reader = actor("study", "reader");
    let mut request = query("periwinkle");
    let flat = search(&pool, &reader, &request, RankingProfile::Flat).await?;
    assert_eq!(
        flat.memories
            .iter()
            .map(|m| m.title.as_str())
            .collect::<Vec<_>>(),
        ["Reader private", "Allowed upward"]
    );
    assert_eq!(
        flat.canon
            .iter()
            .map(|c| c.summary.as_str())
            .collect::<Vec<_>>(),
        ["Exact commons", "Related local"]
    );

    let foreign = actor("foreign", "reader");
    let registered = search(&pool, &foreign, &request, RankingProfile::Flat).await?;
    assert_eq!(registered.memories[0].title, "Foreign room");
    assert_eq!(registered.canon.len(), 2);

    let unknown = actor("foreign", "unknown");
    let denied = search(&pool, &unknown, &request, RankingProfile::Flat).await?;
    assert!(denied.memories.is_empty() && denied.canon.is_empty());

    sqlx::query("UPDATE spirits SET status='retired', retired_at=now() WHERE room='foreign'")
        .execute(&pool)
        .await?;
    let retired = search(&pool, &foreign, &request, RankingProfile::Flat).await?;
    assert!(retired.memories.is_empty() && retired.canon.is_empty());

    request.limit = NonZeroU16::new(1);
    let work = search(&pool, &reader, &request, RankingProfile::Work).await?;
    assert_eq!(
        work.memories
            .iter()
            .map(|m| m.title.as_str())
            .collect::<Vec<_>>(),
        ["Allowed upward"]
    );
    assert_eq!(
        work.canon
            .iter()
            .map(|c| c.summary.as_str())
            .collect::<Vec<_>>(),
        ["Exact commons"]
    );

    let injected = search(
        &pool,
        &reader,
        &query("%' OR TRUE --"),
        RankingProfile::Flat,
    )
    .await?;
    assert!(injected.memories.is_empty() && injected.canon.is_empty());
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn content_scan_matches_postgres_across_batches_and_excludes_handoffs(
    pool: PgPool,
) -> Result<(), Error> {
    seed(&pool).await?;
    let reader = actor("study", "reader");
    let text = "investigate recall content lane latency on the tower";
    sqlx::query(
        "INSERT INTO memories(room,operator_key,title,body)
         SELECT 'study','reader',i::text,md5(i::text) FROM generate_series(1,260) AS i",
    )
    .execute(&pool)
    .await?;
    sqlx::query(
        "INSERT INTO memories(room,operator_key,kind,title,body) VALUES
         ('study','reader','paper-boat','handoff',$1),
         ('study','writer','memory','private',$1),
         ('foreign','reader','memory','foreign',$1),
         ('study','reader','memory','late',repeat('unrelated ',100) || $1),
         ('study','reader','memory','gapped','investigate latency when the recall content lane scans the tower'),
         ('study','reader','memory','unicode','ação — recall content lane'),
         ('study','reader','memory',$1,'title only')",
    )
    .bind(text)
    .execute(&pool)
    .await?;

    for probe in [
        text,
        "ação — recall content lane",
        "recall CONTENT lane recall content lane",
        "handoff",
    ] {
        let expected: Vec<(i64, f64)> = sqlx::query_as(
            "SELECT id,greatest(word_similarity($1,title),word_similarity($1,body))::float8 AS score
             FROM memories WHERE room='study' AND operator_key='reader' AND kind='memory'
             AND greatest(word_similarity($1,title),word_similarity($1,body)) >= 0.30
             ORDER BY score DESC,id LIMIT 12",
        )
        .bind(probe)
        .fetch_all(&pool)
        .await?;
        let result = search(&pool, &reader, &query(probe), RankingProfile::Flat).await?;

        assert_eq!(
            result
                .memories
                .iter()
                .map(|m| (m.id, m.score))
                .collect::<Vec<_>>(),
            expected,
            "{probe}"
        );

        if probe == text {
            let late = result.memories.iter().find(|m| m.title == "late").unwrap();
            assert!(late.excerpt.contains(text));
        }
    }

    Ok(())
}

#[sqlx::test(migrations = false)]
async fn semantic_search_reads_committed_body_bound_passage_only_in_scope(
    pool: PgPool,
) -> Result<(), Error> {
    seed(&pool).await?;
    let http = embed_endpoint().await;
    let writer = actor("study", "reader");
    let memory = RememberWrite::Memory {
        title: NonEmptyText::parse("Orchard").unwrap(),
        body: NonEmptyText::parse("Fruit grows on trees").unwrap(),
        scope: VisibilityScope::Private {},
        event_date: None,
        supersedes: None,
    };
    let (embedding, ()) = tokio::join!(
        http.0.passage("Fruit grows on trees"),
        reply(
            &http.1,
            "passage: Fruit grows on trees",
            r#"{"model":"test:latest","embeddings":[[3,4]]}"#
        )
    );
    let embedding = embedding?;
    let mut tx = pool.begin().await?;
    remember::write(&mut tx, &writer, &memory, None).await?;
    let id = remember::write(&mut tx, &writer, &memory, Some(&embedding)).await?;
    remember::write(
        &mut tx,
        &actor("study", "writer"),
        &memory,
        Some(&embedding),
    )
    .await?;
    remember::write(
        &mut tx,
        &actor("foreign", "reader"),
        &memory,
        Some(&embedding),
    )
    .await?;
    tx.commit().await?;

    // An empty lexical shortlist must not exclude a semantic-only hit.
    let request = query("zqxv jklm bcdp vvvv qqqq zzzzz");
    assert!(
        search(&pool, &writer, &request, RankingProfile::Flat)
            .await?
            .memories
            .is_empty()
    );
    let (result, ()) = tokio::join!(
        search_semantic(
            &pool,
            &writer,
            &request,
            RankingProfile::Flat,
            &http.0,
            UnitFraction::parse(0.9).unwrap()
        ),
        reply(
            &http.1,
            "query: zqxv jklm bcdp vvvv qqqq zzzzz",
            r#"{"model":"test:latest","embeddings":[[6,8]]}"#
        )
    );
    let result = result?;
    assert_eq!(
        result.memories.iter().map(|m| m.id).collect::<Vec<_>>(),
        [id]
    );
    assert_eq!(result.memories[0].excerpt, "Fruit grows on trees");
    assert_eq!(result.memories[0].semantic_score, Some(1.0));

    let (result, ()) = tokio::join!(
        http.0.embed("zqxv".into()),
        reply(
            &http.1,
            "query: zqxv",
            r#"{"model":"wrong","embeddings":[[6,8]]}"#
        )
    );
    assert!(matches!(result, Err(Error::Refused(_))));
    Ok(())
}

async fn embed_endpoint() -> (EmbedClient, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/api/embed", listener.local_addr().unwrap())
        .parse()
        .unwrap();
    (
        EmbedClient::new(
            url,
            "test:latest".into(),
            NonZeroUsize::new(2).unwrap(),
            Duration::from_secs(2),
        )
        .unwrap(),
        listener,
    )
}

async fn reply(listener: &TcpListener, input: &str, json: &str) {
    timeout(Duration::from_secs(3), async {
        let (stream, _) = listener.accept().await.unwrap();
        let mut wire = BufReader::new(stream);
        let mut headers = String::new();
        loop {
            let start = headers.len();
            assert_ne!(wire.read_line(&mut headers).await.unwrap(), 0);
            if &headers[start..] == "\r\n" { break; }
        }
        assert!(headers.starts_with("POST /api/embed HTTP/1.1\r\n"));
        let size = headers.lines().find_map(|line| line.strip_prefix("content-length: ")).unwrap().parse().unwrap();
        let mut body = vec![0; size];
        wire.read_exact(&mut body).await.unwrap();
        assert!(std::str::from_utf8(&body).unwrap().contains(&format!("\"input\":\"{input}\"")));
        wire.get_mut().write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}", json.len()).as_bytes()).await.unwrap();
    }).await.unwrap();
}
