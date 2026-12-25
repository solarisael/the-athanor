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
        include_neighbors: false,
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
async fn historical_dates_and_bm25f_exclude_private_neighbors(pool: PgPool) -> Result<(), Error> {
    seed(&pool).await?;
    sqlx::raw_sql(
        "INSERT INTO memories(room,operator_key,title,body,event_date) VALUES
         ('study',NULL,'opal','the','2020-01-01'),
         ('study','reader','other','opal',NULL),
         ('study','writer','private','opal','2020-01-01');
         INSERT INTO memory_amendments(memory_id,changed)
         SELECT id,title FROM memories;",
    )
    .execute(&pool)
    .await?;

    let reader = actor("study", "reader");
    let date = search(&pool, &reader, &query("2020-01-01"), RankingProfile::Flat).await?;
    assert_eq!(date.memories.len(), 1);
    assert_eq!(
        date.memories[0].event_date.unwrap().to_string(),
        "2020-01-01"
    );
    assert_eq!(date.memories[0].amendments, ["opal"]);

    let terms = query("what do you think about the opal");
    let hits = search(&pool, &reader, &terms, RankingProfile::Flat)
        .await?
        .memories;
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].title, "opal");
    assert!(hits[0].bm25f_score > hits[1].bm25f_score);
    assert!(hits[1].bm25f_score > 0.0 && hits[1].lexical_score < 0.30);
    assert!(
        search(&pool, &reader, &query("the"), RankingProfile::Flat)
            .await?
            .memories
            .is_empty()
    );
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

        let mut fuzzy: Vec<_> = result
            .memories
            .iter()
            .filter(|m| m.lexical_score >= 0.30)
            .map(|m| (m.id, m.lexical_score))
            .collect();
        fuzzy.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        assert_eq!(fuzzy, expected, "{probe}");
        assert!(
            result
                .memories
                .iter()
                .all(|m| !matches!(m.title.as_str(), "handoff" | "foreign" | "private"))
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
        room: None,
        title: NonEmptyText::parse("Orchard").unwrap(),
        body: NonEmptyText::parse("Fruit grows on trees").unwrap(),
        scope: VisibilityScope::Private {},
        event_date: None,
        supersedes: None,
    };
    let (embedding, ()) = tokio::join!(
        http.0
            .passage(NonEmptyText::parse("Fruit grows on trees").unwrap()),
        reply(
            &http.1,
            "passage: Fruit grows on trees",
            r#"{"model":"test:latest","embeddings":[[3,4]]}"#
        )
    );
    let embedding = embedding?;
    let mut tx = pool.begin().await?;
    remember::write(&mut tx, &writer, &memory, None).await?;
    let (id, _) = remember::write(&mut tx, &writer, &memory, Some(&embedding)).await?;
    // A private record from a previous operator remains after reassignment.
    sqlx::query(
        "WITH prior AS (
            INSERT INTO memories(room,operator_key,title,body)
            SELECT room,'writer',title,body FROM memories WHERE id=$1 RETURNING id
         )
         INSERT INTO akasha_embeddings(memory_id,model,embedding)
         SELECT prior.id,e.model,e.embedding FROM prior CROSS JOIN akasha_embeddings e
         WHERE e.memory_id=$1 RETURNING memory_id",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    remember::write(
        &mut tx,
        &actor("foreign", "reader"),
        &memory,
        Some(&embedding),
    )
    .await?;
    tx.commit().await?;

    // Same-room vectors that cannot supply a cosine must not break or enter Recall.
    sqlx::raw_sql(
        "WITH invalid AS (
        INSERT INTO memories(room,operator_key,title,body)
        SELECT 'study','reader',i::text,'Orchard' FROM generate_series(1,9) i RETURNING id,title
    ) INSERT INTO akasha_embeddings(memory_id,model,embedding)
      SELECT id, CASE WHEN title='1' THEN 'other' ELSE 'test:latest' END,
        CASE title WHEN '1' THEN '{3,4}' WHEN '2' THEN '{3,4,5}' WHEN '3' THEN '{0,0}'
                   WHEN '4' THEN '{NaN,4}' WHEN '5' THEN '{3,Infinity}'
                   WHEN '6' THEN '{3,NULL}' WHEN '7' THEN '{-3,-4}'
                   WHEN '8' THEN '{{1,2},{3,4}}' ELSE '[0:1]={3,4}' END::real[] FROM invalid",
    )
    .execute(&pool)
    .await?;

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

    let input = NonEmptyText::parse("zqxv").unwrap();
    let (result, ()) = tokio::join!(
        http.0.embed(&input),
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
            NonEmptyText::parse("test:latest").unwrap(),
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
