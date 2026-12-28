//! Semantic recall through PostgreSQL and a real loopback HTTP endpoint.
mod embedding;

use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use akasha::EmbedClient;
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use dispatch::{Embeddings, HouseBackend, PgHouse, RoomIdentity};
use embedding::{MODEL, PendingEmbedding, client, read_request, send_reply};
use hearth_ids::{NonEmptyText, OperatorKey, RoomKey, Slug};
use protocol::{
    ClientEnvelope, Failure, FailureClass, RecallHit, ServerResponse as R,
    commands::commons::{LessonFire, LessonView, Reply},
};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_util::task::TaskTracker;
use uuid::Uuid;

const FRUIT: &str = "Fruit grows on trees";
const LESSON_BODY: &str = "Fruit forms on last year's growth";
/// Shares no word and no trigram neighborhood with the stored memories.
const DISTANT: &str = "zqxv jklm bcdp vvvv";

/// `Some` replaces the healthy answer with a fixed status and body.
type Fault = Arc<Mutex<Option<(u16, &'static str)>>>;

struct Ollama {
    address: SocketAddr,
    fault: Fault,
}

impl Ollama {
    async fn start() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let fault = Fault::default();
        let shared = fault.clone();

        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                answer(stream, &shared).await.unwrap();
            }
        });

        Ok(Self { address, fault })
    }

    fn fail_with(&self, status: u16, body: &'static str) {
        *self.fault.lock().unwrap() = Some((status, body));
    }

    fn recover(&self) {
        *self.fault.lock().unwrap() = None;
    }
}

async fn answer(stream: TcpStream, fault: &Fault) -> Result<()> {
    let (stream, request) = read_request(stream).await?;
    let input = request["input"].as_str().context("missing input")?;

    // A lesson passage may also include its title and rule. Everything else is orthogonal.
    let vector = if input
        .strip_prefix("passage: ")
        .is_some_and(|s| s == FRUIT || s.contains(LESSON_BODY))
    {
        json!([3, 4])
    } else if input == format!("query: {DISTANT}") {
        json!([6, 8])
    } else {
        json!([4, -3])
    };
    let healthy = json!({"model": request["model"], "embeddings": [vector]}).to_string();
    let (status, body) = match *fault.lock().unwrap() {
        Some((status, body)) => (status, body.to_owned()),
        None => (200, healthy),
    };
    send_reply(stream, status, &body).await
}

fn patient(address: SocketAddr) -> Result<Arc<EmbedClient>> {
    client(address, MODEL, Duration::from_secs(5))
}

async fn install(pool: &PgPool) -> Result<()> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await?;
    akasha::install(pool).await?;
    insula::install(pool).await?;
    lessons::install(pool).await?;
    sqlx::raw_sql(
        "INSERT INTO operators(operator_key,display_name) VALUES ('reader','Reader');
         INSERT INTO spirits(room,operator_key,spirit_name) VALUES ('north','reader','North')",
    )
    .execute(pool)
    .await?;
    Ok(())
}

fn house(pool: &PgPool, embed: Option<Arc<EmbedClient>>) -> Result<HouseBackend> {
    let embeddings = embed.map(|client| Embeddings::new(pool, client, TaskTracker::new()));
    house_with_embeddings(pool, embeddings)
}

fn house_with_embeddings(pool: &PgPool, embeddings: Option<Embeddings>) -> Result<HouseBackend> {
    let identity = RoomIdentity {
        room: RoomKey::parse("north")?,
        operator: Some(OperatorKey::parse("reader")?),
    };
    let house = PgHouse::new(pool.clone(), identity, Slug::parse("orchard")?, [7; 32]);

    Ok(HouseBackend::Postgres(match embeddings {
        Some(embeddings) => house.with_embeddings(embeddings),
        None => house,
    }))
}

async fn ask(house: &HouseBackend, command: Value) -> Result<R> {
    ask_until(house, command, None).await
}

async fn ask_until(
    house: &HouseBackend,
    command: Value,
    expires_at: Option<DateTime<Utc>>,
) -> Result<R> {
    let frame: ClientEnvelope = serde_json::from_value(json!({
        "meta": {"room": "north", "request_id": Uuid::new_v4(), "expires_at": expires_at},
        "command": command
    }))?;
    Ok(house.execute(&frame).await?)
}

async fn write(house: &HouseBackend, command: Value) -> Result<String> {
    let R::RememberWrite { id } = ask(house, command).await? else {
        bail!("missing write receipt")
    };
    Ok(id)
}

async fn remember(house: &HouseBackend, title: &str, body: &str) -> Result<String> {
    let command = json!({"type": "remember_write", "kind": "memory",
        "scope": {"scope": "private"}, "title": title, "body": body});
    write(house, command).await
}

async fn recall(house: &HouseBackend, query: &str) -> Result<Vec<RecallHit>> {
    let query = json!({"type": "recall_query", "query": query});
    let R::Recall { hits } = ask(house, query).await? else {
        bail!("missing recall")
    };
    Ok(hits)
}

async fn context(house: &HouseBackend, query: &str) -> Result<String> {
    prepare(house, query, None).await
}

async fn prepare(house: &HouseBackend, query: &str, project: Option<&str>) -> Result<String> {
    let query =
        json!({"type": "prepare_context", "query": query, "project": project, "max_bytes": 2048});
    let R::ContextPrepared { text } = ask(house, query).await? else {
        bail!("missing context")
    };
    Ok(text)
}

async fn embeddings(pool: &PgPool) -> Result<i64> {
    let count = sqlx::query_scalar("SELECT count(*) FROM akasha_embeddings")
        .fetch_one(pool)
        .await?;
    Ok(count)
}

async fn blocked_write(
    pool: &PgPool,
    command: Value,
    passage: &str,
    lifetime: Duration,
    receipt_limit: Duration,
) -> Result<(R, PendingEmbedding)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let client = client(listener.local_addr()?, MODEL, Duration::from_secs(45))?;
    let tasks = TaskTracker::new();
    let embeddings = Embeddings::new(pool, client, tasks.clone());
    let house = house_with_embeddings(pool, Some(embeddings))?;

    let incoming = async {
        let (stream, _) = listener.accept().await?;
        PendingEmbedding::receive(stream, tasks, passage).await
    };
    let receipt = ask_until(&house, command, Some(Utc::now() + lifetime));
    let exchange = async { tokio::try_join!(receipt, incoming) };
    timeout(receipt_limit, exchange)
        .await
        .context("expected a write receipt and an unanswered embedding request")?
}

#[sqlx::test(migrations = false)]
async fn slow_embedding_does_not_hold_a_private_house_memory_receipt(pool: PgPool) -> Result<()> {
    install(&pool).await?;
    let body = "orchard ".repeat(521) + "bud";
    assert_eq!(body.len(), 4171);

    for (lifetime, limit) in [
        (Duration::from_secs(15), Duration::from_secs(3)),
        // A one-second frame must leave room for delivery, not spend a full second waiting.
        (Duration::from_secs(1), Duration::from_millis(800)),
    ] {
        let command = json!({
            "type": "remember_write", "kind": "memory", "room": "house",
            "scope": {"scope": "private"}, "title": "Orchard", "body": body
        });
        let (reply, pending) = blocked_write(&pool, command, &body, lifetime, limit).await?;
        if lifetime == Duration::from_secs(1) {
            // Keep the HTTP request in flight beyond the original RPC expiry.
            tokio::time::sleep(lifetime).await;
        }
        let R::RememberWrite { id } = reply else {
            bail!("missing memory receipt")
        };
        let id: i64 = id.parse()?;
        let stored: String = sqlx::query_scalar(
            "SELECT m.body FROM memories m JOIN akasha_commons_rooms c USING(room)
             WHERE m.id=$1 AND m.operator_key='reader' AND m.scope='private'
               AND NOT EXISTS (SELECT FROM akasha_embeddings WHERE memory_id=m.id)",
        )
        .bind(id)
        .fetch_one(&pool)
        .await?;
        assert_eq!(stored, body);

        pending.release([3.0, 4.0]).await?;
        let vector: Vec<f32> = sqlx::query_scalar(
            "SELECT embedding FROM akasha_embeddings WHERE memory_id=$1 AND model=$2",
        )
        .bind(id)
        .bind(MODEL)
        .fetch_one(&pool)
        .await?;
        assert_eq!(vector, [3.0, 4.0]);
    }
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn saturation_skips_vectors_not_writes_and_drain_finishes_admitted_jobs(
    pool: PgPool,
) -> Result<()> {
    install(&pool).await?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let tasks = TaskTracker::new();
    let provider = client(listener.local_addr()?, MODEL, Duration::from_secs(45))?;
    let shared = Embeddings::new(&pool, provider, tasks.clone());
    let first = house_with_embeddings(&pool, Some(shared.clone()))?;
    let second = house_with_embeddings(&pool, Some(shared))?;

    // No inline budget. Leave all eight responses pending across two backends.
    let mut admitted = Vec::new();
    for index in 0..8 {
        let command = json!({"type":"remember_write","kind":"memory","title":"Admitted",
            "scope":{"scope":"private"},"body":format!("body {index}")});
        let deadline = Utc::now() + Duration::from_millis(500);
        let R::RememberWrite { id } = ask_until(&first, command, Some(deadline)).await? else {
            bail!("missing write receipt")
        };
        admitted.push(id.parse::<i64>()?);
    }
    let overflow = timeout(Duration::from_secs(1), remember(&second, "Overflow", FRUIT)).await??;
    assert_eq!(tasks.len(), 8);
    let body: String = sqlx::query_scalar("SELECT body FROM memories WHERE id=$1")
        .bind(overflow.parse::<i64>()?)
        .fetch_one(&pool)
        .await?;
    assert_eq!(body, FRUIT);

    tasks.close();
    timeout(Duration::from_secs(5), async {
        for _ in &admitted {
            let (stream, _) = listener.accept().await?;
            answer(stream, &Fault::default()).await?;
        }
        tasks.wait().await;
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    let stored: Vec<i64> =
        sqlx::query_scalar("SELECT memory_id FROM akasha_embeddings ORDER BY memory_id")
            .fetch_all(&pool)
            .await?;
    assert_eq!(stored, admitted);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn a_new_memory_is_found_by_meaning_alone(pool: PgPool) -> Result<()> {
    install(&pool).await?;
    let ollama = Ollama::start().await?;
    let tasks = TaskTracker::new();
    let provider = Embeddings::new(&pool, patient(ollama.address)?, tasks.clone());
    let semantic = house_with_embeddings(&pool, Some(provider))?;
    let lexical = house(&pool, None)?;

    let command = json!({"type":"remember_write", "kind":"memory",
        "scope":{"scope":"private"}, "title":"Orchard", "body":FRUIT});
    let deadline = Utc::now() + Duration::from_secs(15);
    let R::RememberWrite { id: fruit } = ask_until(&semantic, command, Some(deadline)).await?
    else {
        bail!("missing warm write receipt")
    };
    assert!(tasks.is_empty(), "warm embedding outlived its receipt");
    assert_eq!(embeddings(&pool).await?, 1);
    remember(&semantic, "Harbour", "Boats sleep at low tide").await?;
    assert_eq!(embeddings(&pool).await?, 2);

    // Without the provider the same words reach nothing, so only the vector can match.
    assert!(recall(&lexical, DISTANT).await?.is_empty());
    assert!(!context(&lexical, DISTANT).await?.contains(FRUIT));

    let hits = recall(&semantic, DISTANT).await?;
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].id, fruit);
    assert!(context(&semantic, DISTANT).await?.contains(FRUIT));

    // A house without a provider keeps writing, and stores no vector.
    remember(&lexical, "Plain", "No vector here").await?;
    assert_eq!(embeddings(&pool).await?, 2);
    Ok(())
}

async fn assert_lexical_only(pool: &PgPool, house: &HouseBackend, case: &str) -> Result<()> {
    let id = remember(house, case, "lantern beside the gate")
        .await
        .with_context(|| format!("{case}: remember"))?;
    let hits = recall(house, "lantern")
        .await
        .with_context(|| format!("{case}: recall"))?;

    assert!(hits.iter().any(|hit| hit.id == id), "{case}: {hits:?}");
    assert!(context(house, "lantern").await?.contains("beside the gate"));
    assert_eq!(embeddings(pool).await?, 0, "{case}");
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn provider_failures_leave_lexical_recall_and_durable_writes(pool: PgPool) -> Result<()> {
    install(&pool).await?;
    let ollama = Ollama::start().await?;
    let served = house(&pool, Some(patient(ollama.address)?))?;

    for (case, status, body) in [
        (
            "server error",
            500,
            r#"{"model":"test:latest","embeddings":[[3,4]]}"#,
        ),
        ("not json", 200, "<html>"),
        (
            "wrong model",
            200,
            r#"{"model":"other","embeddings":[[3,4]]}"#,
        ),
        (
            "no vector",
            200,
            r#"{"model":"test:latest","embeddings":[]}"#,
        ),
        (
            "short vector",
            200,
            r#"{"model":"test:latest","embeddings":[[3]]}"#,
        ),
        (
            "zero vector",
            200,
            r#"{"model":"test:latest","embeddings":[[0,0]]}"#,
        ),
        (
            "infinite vector",
            200,
            r#"{"model":"test:latest","embeddings":[[1e39,1]]}"#,
        ),
    ] {
        ollama.fail_with(status, body);
        assert_lexical_only(&pool, &served, case).await?;
    }

    // The initial provider must be contacted, but its redirect target must not be.
    let redirect = TcpListener::bind("127.0.0.1:0").await?;
    let target = std::net::TcpListener::bind("127.0.0.1:0")?;
    target.set_nonblocking(true)?;
    let redirected = house(
        &pool,
        Some(client(
            redirect.local_addr()?,
            MODEL,
            Duration::from_secs(1),
        )?),
    )?;
    let respond = async {
        use tokio::io::AsyncWriteExt;
        let (stream, _) = redirect.accept().await?;
        let (mut stream, request) = read_request(stream).await?;
        assert_eq!(request["input"], "passage: lantern at the pier");
        let address = target.local_addr()?;
        let response = format!(
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{address}/next\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(response.as_bytes()).await?;
        Ok::<_, anyhow::Error>(())
    };
    let (saved, ()) = timeout(Duration::from_secs(3), async {
        tokio::try_join!(
            remember(&redirected, "dock", "lantern at the pier"),
            respond
        )
    })
    .await??;
    assert_eq!(
        target.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(embeddings(&pool).await?, 0);
    assert!(
        recall(&house(&pool, None)?, "pier")
            .await?
            .iter()
            .any(|hit| hit.id == saved)
    );

    let closed = TcpListener::bind("127.0.0.1:0").await?;
    let address = closed.local_addr()?;
    drop(closed);
    let stopped = house(&pool, Some(patient(address)?))?;
    assert_lexical_only(&pool, &stopped, "closed port").await?;

    // The kernel accepts the connection, but nobody ever answers.
    let silent = TcpListener::bind("127.0.0.1:0").await?;
    let impatient = client(silent.local_addr()?, MODEL, Duration::from_millis(100))?;
    let hung = house(&pool, Some(impatient))?;
    assert_lexical_only(&pool, &hung, "timeout").await?;

    // The same house uses the provider again as soon as it answers.
    ollama.recover();
    let fruit = remember(&served, "Orchard", FRUIT).await?;
    let hits = recall(&served, DISTANT).await?;
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].id, fruit);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn a_vector_that_cannot_be_stored_never_unsays_the_memory(pool: PgPool) -> Result<()> {
    install(&pool).await?;
    let ollama = Ollama::start().await?;
    let house = house(&pool, Some(patient(ollama.address)?))?;
    sqlx::query("ALTER TABLE akasha_embeddings ADD CHECK (model <> 'test:latest')")
        .execute(&pool)
        .await?;

    let id = remember(&house, "Orchard", FRUIT).await?;

    assert_eq!(embeddings(&pool).await?, 0);
    let hits = recall(&house, "fruit trees").await?;
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].id, id);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn upsert_replaces_an_old_model_and_refuses_another_body(pool: PgPool) -> Result<()> {
    install(&pool).await?;
    let ollama = Ollama::start().await?;
    let house = house(&pool, None)?;
    let id: i64 = remember(&house, "Orchard", FRUIT).await?.parse()?;
    let fruit = NonEmptyText::parse(FRUIT)?;

    for model in ["old:latest", MODEL] {
        client(ollama.address, model, Duration::from_secs(5))?
            .passage(fruit.clone())
            .await?
            .upsert(&pool, id)
            .await?;
    }

    let foreign = patient(ollama.address)?
        .passage(NonEmptyText::parse("Boats sleep at low tide")?)
        .await?;
    assert!(foreign.upsert(&pool, id).await.is_err());

    let stored: Vec<(i64, String, Vec<f32>)> =
        sqlx::query_as("SELECT memory_id,model,embedding FROM akasha_embeddings")
            .fetch_all(&pool)
            .await?;
    assert_eq!(stored, [(id, MODEL.to_owned(), vec![3.0, 4.0])]);
    Ok(())
}

async fn lesson(house: &HouseBackend, mut fields: Value) -> Result<i64> {
    fields["type"] = "remember_write".into();
    fields["kind"] = "lesson".into();
    fields["family"] = "coding".into();
    Ok(write(house, fields).await?.parse()?)
}

async fn search(house: &HouseBackend, mut filters: Value) -> Result<Vec<LessonView>> {
    filters["type"] = "commons".into();
    filters["action"] = "lessons_query".into();
    filters["family"] = "coding".into();
    let R::Commons(Reply::LessonsQuery { lessons, more }) = ask(house, filters).await? else {
        bail!("missing lessons")
    };
    assert!(!more);
    Ok(lessons)
}

async fn update(house: &HouseBackend, id: i64, title: &str, patch: Value) -> Result<LessonView> {
    let command = json!({"type":"commons","action":"lesson_update","patch":patch,
        "target":{"family":"coding","id":id,"expected_title":title}});
    let R::Commons(Reply::LessonUpdate { lesson }) = ask(house, command).await? else {
        bail!("missing updated lesson")
    };
    Ok(*lesson)
}

async fn mode(house: &HouseBackend, mode: &str) -> Result<()> {
    let set = json!({"type":"library","action":"recall_policy_set","mode":mode});
    ask(house, set).await?;
    Ok(())
}

fn cards(text: &str) -> Vec<&str> {
    let (_, section) = text.split_once("\n## Relevant lessons\n").expect(text);
    section
        .lines()
        .take_while(|line| !line.is_empty() && !line.starts_with("## "))
        .map(|line| line.strip_prefix("- ").unwrap_or(line))
        .collect()
}

async fn assert_lesson_vector(
    pool: &PgPool,
    id: i64,
    body: &str,
    expected: Option<&[f32]>,
) -> Result<()> {
    let (stored, model, vector): (String, Option<String>, Option<Vec<f32>>) = sqlx::query_as(
        "SELECT l.body,e.model,e.embedding FROM lessons l
         LEFT JOIN lesson_embeddings e ON e.lesson_id=l.id WHERE l.id=$1",
    )
    .bind(id)
    .fetch_one(pool)
    .await?;
    assert_eq!(stored, body);
    assert_eq!(model.as_deref(), expected.map(|_| MODEL));
    assert_eq!(vector.as_deref(), expected);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn slow_embeddings_do_not_hold_lesson_write_or_update_receipts(pool: PgPool) -> Result<()> {
    install(&pool).await?;
    let command = json!({
        "type": "remember_write", "kind": "lesson", "family": "coding",
        "slug": "prune", "title": "Pruning", "rule": "Cut above a bud", "body": LESSON_BODY
    });
    let (reply, original) = blocked_write(
        &pool,
        command,
        &format!("Pruning\nCut above a bud\n{LESSON_BODY}"),
        Duration::from_secs(15),
        Duration::from_secs(3),
    )
    .await?;
    let R::RememberWrite { id } = reply else {
        bail!("missing lesson receipt")
    };
    let id: i64 = id.parse()?;
    assert_lesson_vector(&pool, id, LESSON_BODY, None).await?;

    let body = "Remove crossing branches";
    let command = json!({
        "type": "commons", "action": "lesson_update",
        "target": {"family": "coding", "id": id, "expected_title": "Pruning"},
        "patch": {"body": body}
    });
    let (reply, pending) = blocked_write(
        &pool,
        command,
        &format!("Pruning\nCut above a bud\n{body}"),
        Duration::from_secs(1),
        Duration::from_millis(800),
    )
    .await?;
    let R::Commons(Reply::LessonUpdate { lesson }) = reply else {
        bail!("missing lesson update receipt")
    };
    assert_eq!(lesson.id.get(), id);
    assert_eq!(lesson.body.as_str(), body);
    assert_lesson_vector(&pool, id, body, None).await?;
    pending.release([4.0, -3.0]).await?;
    assert_lesson_vector(&pool, id, body, Some(&[4.0, -3.0])).await?;

    // A late answer to the initial write must not overwrite the edited lesson's vector.
    original.release([3.0, 4.0]).await?;
    assert_lesson_vector(&pool, id, body, Some(&[4.0, -3.0])).await?;
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn a_locked_lesson_cannot_pin_embedding_shutdown(pool: PgPool) -> Result<()> {
    install(&pool).await?;
    let command = json!({"type":"remember_write","kind":"lesson","family":"coding",
        "slug":"prune","title":"Pruning","body":LESSON_BODY});
    let (reply, pending) = blocked_write(
        &pool,
        command,
        &format!("Pruning\n\n{LESSON_BODY}"),
        Duration::from_secs(1),
        Duration::from_millis(800),
    )
    .await?;
    let R::RememberWrite { id } = reply else {
        bail!("missing lesson receipt")
    };
    let id: i64 = id.parse()?;
    let mut lock = pool.begin().await?;
    sqlx::query("SELECT id FROM lessons WHERE id=$1 FOR UPDATE")
        .bind(id)
        .fetch_one(&mut *lock)
        .await?;
    pending.release([3.0, 4.0]).await?;
    lock.rollback().await?;
    assert_lesson_vector(&pool, id, LESSON_BODY, None).await?;
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn lesson_vectors_follow_edits_and_never_outlive_a_failed_refresh(
    pool: PgPool,
) -> Result<()> {
    install(&pool).await?;
    let ollama = Ollama::start().await?;
    let semantic = house(&pool, Some(patient(ollama.address)?))?;
    let lexical = house(&pool, None)?;
    mode(&semantic, "work").await?;
    let seed =
        json!({"slug":"prune","title":"Pruning","rule":"Cut above a bud","body":LESSON_BODY});
    let id = lesson(&semantic, seed).await?;
    assert_lesson_vector(&pool, id, LESSON_BODY, Some(&[3.0, 4.0])).await?;
    let distant = json!({"query":DISTANT});
    assert!(search(&lexical, distant.clone()).await?.is_empty());
    assert!(
        !context(&lexical, DISTANT)
            .await?
            .contains("## Relevant lessons")
    );

    for failed in [false, true] {
        if failed {
            // Only a successful update may restore the semantic match.
            let patch = json!({"body":LESSON_BODY,"rule":"Cut above a bud"});
            update(&semantic, id, "Pruning", patch).await?;
            assert_lesson_vector(&pool, id, LESSON_BODY, Some(&[3.0, 4.0])).await?;
        }
        let found = search(&semantic, distant.clone()).await?;
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].id.get(), found[0].body.as_str()),
            (id, LESSON_BODY)
        );
        let text = context(&semantic, DISTANT).await?;
        assert_eq!(cards(&text), [format!("[{id}] Pruning — Cut above a bud")]);
        assert!(!text.contains(LESSON_BODY), "{text}");

        let (fallback, slug) = if failed {
            ollama.fail_with(500, "{}");
            (&semantic, "outage")
        } else {
            (&lexical, "offline")
        };
        let patch = json!({"body":"lantern beside the gate","rule":"Keep it lit"});
        update(fallback, id, "Pruning", patch).await?;
        let hits = search(fallback, json!({"query":"lantern"})).await?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id.get(), id);
        let text = context(fallback, "lantern").await?;
        assert_eq!(cards(&text), [format!("[{id}] Pruning — Keep it lit")]);
        assert!(!text.contains("beside the gate"), "{text}");

        let fresh = lesson(
            fallback,
            json!({"slug":slug,"title":slug,"body":LESSON_BODY}),
        )
        .await?;
        let hits = search(fallback, json!({"query":slug})).await?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id.get(), fresh);
        ollama.recover();
        assert!(search(&semantic, distant.clone()).await?.is_empty());
        let text = context(&semantic, DISTANT).await?;
        assert!(!text.contains("## Relevant lessons"), "{text}");
    }
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn familiar_task_uses_vectors_and_keeps_word_matches_during_outage(
    pool: PgPool,
) -> Result<()> {
    install(&pool).await?;
    let ollama = Ollama::start().await?;
    let north = house(&pool, Some(patient(ollama.address)?))?;
    lesson(
        &north,
        json!({"slug":"tree","title":"Tree","body":LESSON_BODY}),
    )
    .await?;
    sqlx::query(
        "INSERT INTO lessons(family,scope,slug,title,body)
         VALUES ('coding','house','local','Local rule','zqxv in a longer task')",
    )
    .execute(&pool)
    .await?;

    for healthy in [true, false] {
        if !healthy {
            ollama.fail_with(503, "{}");
        }

        let request = json!({
            "type":"prepare_context","familiar":"explore","query":DISTANT,"max_bytes":1024
        });
        let R::ContextPrepared { text } = ask(&north, request).await? else {
            bail!("missing context")
        };

        assert_eq!(text.contains(LESSON_BODY), healthy, "{text}");
        assert!(text.contains("zqxv in a longer task"), "{text}");
    }
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn auto_recognizes_natural_work_without_treating_chat_as_a_task(pool: PgPool) -> Result<()> {
    install(&pool).await?;
    let north = house(&pool, None)?;
    lesson(
        &north,
        json!({"slug":"quests","title":"Quest state","body":"Resuming a quest after a parser test",
               "rule":"Keep the previous state"}),
    )
    .await?;

    for query in [
        "hey let's fix the quest state",
        "gotta make quests",
        "gotta make a parser",
        "could you make a faster parser?",
        "why is quest state missing in src/main.rs:12?",
        "what happens to quests in Store::load()?",
        "our repo lost the quest state",
    ] {
        let text = context(&north, query).await?;
        assert!(text.contains("Turn (Work):"), "{text}");
        assert!(
            text.contains("Quest state — Keep the previous state"),
            "{text}"
        );
        assert!(!text.contains("Resuming a quest"), "{text}");
    }

    for query in [
        "how are you today?",
        "I passed my driving test!",
        "you make me happy",
        "we played side quests",
    ] {
        let text = prepare(&north, query, Some("orchard")).await?;
        assert!(text.contains("Turn (Conversation):"), "{text}");
        assert!(!text.contains("## Relevant lessons"), "{text}");
    }
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn relevant_lesson_cards_obey_scope_mode_and_turn_intent(pool: PgPool) -> Result<()> {
    install(&pool).await?;
    let ollama = Ollama::start().await?;
    let north = house(&pool, Some(patient(ollama.address)?))?;
    sqlx::raw_sql(
        "INSERT INTO lessons(id,family,scope,project,slug,title,body) VALUES
         (101,'coding','south',NULL,'foreign','Foreign','berth uwu hell yeah'),
         (102,'project','north','bay','bay','Bay','berth uwu hell yeah'),
         (103,'coding','house',NULL,'rope','Rope','berth uwu hell yeah'),
         (104,'coding','north',NULL,'sail','Sail','berth uwu hell yeah'),
         (105,'project','north','port','pier','Pier','berth uwu hell yeah'),
         (107,'coding','north',NULL,'low','Below threshold',repeat('berth ',250));
         INSERT INTO lesson_embeddings(lesson_id, model, embedding)
         SELECT id,'test:latest',CASE WHEN id=107 THEN ARRAY[3,4] ELSE ARRAY[1,0] END
         FROM lessons",
    )
    .execute(&pool)
    .await?;

    mode(&north, "work").await?;
    let text = context(&north, "berth").await?;
    let mut visible = cards(&text);
    visible.sort_unstable();
    assert_eq!(visible, ["[103] Rope", "[104] Sail"]);

    let port = Some("port");
    for policy in ["work", "mixed", "auto"] {
        mode(&north, policy).await?;
        let text = prepare(&north, "design a berth", port).await?;
        let mut visible = cards(&text);
        visible.sort_unstable();
        assert_eq!(
            visible,
            ["[103] Rope", "[104] Sail", "[105] Pier"],
            "{text}"
        );
        assert!(!text.contains("uwu"), "{text}");
        for ack in ["uwu", "hell yeah"] {
            let text = prepare(&north, ack, port).await?;
            assert!(!text.contains("## Relevant lessons"), "{text}");
        }
    }

    assert!(
        !prepare(&north, "how are you today?", port)
            .await?
            .contains("## Relevant lessons")
    );

    // A fourth match must compete for a slot, not grow the section.
    sqlx::query(
        "INSERT INTO lessons(id,family,scope,slug,title,body)
         VALUES (106,'coding','north','dock','Dock','berth berth berth berth')",
    )
    .execute(&pool)
    .await?;
    sqlx::query("INSERT INTO lesson_embeddings(lesson_id,model,embedding) VALUES (106,'test:latest',ARRAY[4,-3])")
        .execute(&pool).await?;
    for policy in ["work", "mixed", "auto"] {
        mode(&north, policy).await?;
        let text = prepare(&north, "design a berth", port).await?;
        let visible = cards(&text);
        assert_eq!(visible.len(), 3, "{text}");
        assert_eq!(visible[0], "[106] Dock", "{text}");
    }
    for policy in ["conversation", "quiet"] {
        mode(&north, policy).await?;
        let text = prepare(&north, "design a berth", port).await?;
        assert!(!text.contains("## Relevant lessons"), "{text}");
    }
    Ok(())
}

async fn evaluate(house: &HouseBackend, session: &str) -> Result<Vec<LessonFire>> {
    let command = json!({"type":"commons","action":"lessons_evaluate","session_id":session,
        "surfaces":[{"surface":"prose","text":"danger"}]});
    let R::Commons(Reply::LessonsEvaluate { fired, .. }) = ask(house, command).await? else {
        bail!("missing lesson evaluation")
    };
    Ok(fired)
}

#[sqlx::test(migrations = false)]
async fn retired_lessons_keep_history_without_search_cards_or_blocks(pool: PgPool) -> Result<()> {
    install(&pool).await?;
    let ollama = Ollama::start().await?;
    let north = house(&pool, Some(patient(ollama.address)?))?;
    mode(&north, "work").await?;
    let first = json!({"slug":"first","title":"Old","body":LESSON_BODY,"rule":"Stop"});
    let old = lesson(&north, first).await?;
    let block = json!({"trigger":{
        "condition":["danger"],"urgency":"block","repeat_cooldown_secs":3600
    }});
    update(&north, old, "Old", block.clone()).await?;
    for _ in 0..2 {
        let fires = evaluate(&north, "watch").await?;
        assert_eq!(fires.len(), 1);
        assert_eq!(fires[0].lesson_id.get(), old);
        assert_eq!(fires[0].body, LESSON_BODY);
    }

    let foreign: i64 = sqlx::query_scalar(
        "INSERT INTO lessons(family,scope,slug,title,body)
         VALUES ('coding','south','foreign','Foreign','Protected') RETURNING id",
    )
    .fetch_one(&pool)
    .await?;
    let denied = json!({"slug":"partial","title":"Denied","body":LESSON_BODY,"supersedes":foreign});
    assert!(lesson(&north, denied).await.is_err());
    assert_eq!(search(&north, json!({})).await?[0].id.get(), old);

    let replacement = json!({"slug":"first","title":"New","body":LESSON_BODY,"supersedes":old});
    let new = lesson(&north, replacement).await?;
    assert_ne!(old, new);
    assert!(
        lesson(
            &north,
            json!({"slug":"again","title":"Late","body":LESSON_BODY,"supersedes":old})
        )
        .await
        .is_err()
    );
    for session in ["watch", "fresh"] {
        assert!(evaluate(&north, session).await?.is_empty());
    }
    let live = search(&north, json!({})).await?;
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].id.get(), new);
    let view = serde_json::to_value(&live[0])?;
    assert_eq!(view["authority_state"], "active");
    assert_eq!(view.get("rule"), Some(&Value::Null));
    assert_eq!(view.get("superseded_by"), Some(&Value::Null));
    assert_eq!(
        cards(&context(&north, DISTANT).await?),
        [format!("[{new}] New")]
    );

    let hint = json!({"trigger":{"condition":["danger"],"urgency":"remind"}});
    update(&north, new, "New", hint).await?;
    assert_eq!(evaluate(&north, "hint").await?[0].body, "New");
    update(&north, new, "New", json!({"rule":"Pause"})).await?;
    assert_eq!(evaluate(&north, "rule").await?[0].body, "Pause");
    update(&north, new, "New", block).await?;
    let archive = json!({"archive":true});
    let err = update(&north, new, "Stale", archive.clone())
        .await
        .unwrap_err();
    assert_eq!(err.downcast::<Failure>()?.class(), FailureClass::NotFound);
    let fires = evaluate(&north, "watch").await?;
    assert_eq!(fires.len(), 1);
    assert_eq!(fires[0].lesson_id.get(), new);
    assert_eq!(fires[0].body, LESSON_BODY);
    let archived = update(&north, new, "New", archive).await?;
    assert_eq!(
        serde_json::to_value(&archived)?["authority_state"],
        "archived"
    );

    for session in ["watch", "fresh"] {
        assert!(evaluate(&north, session).await?.is_empty());
    }
    for filters in [
        json!({}),
        json!({"ids":[old,new]}),
        json!({"query":"fruit"}),
        json!({"query":DISTANT}),
    ] {
        assert!(search(&north, filters).await?.is_empty());
    }
    assert!(
        !context(&north, DISTANT)
            .await?
            .contains("## Relevant lessons")
    );
    let history = search(&north, json!({"include_inactive":true})).await?;
    let exact = json!({"ids":[old,new],"include_inactive":true});
    assert_eq!(history, search(&north, exact).await?);
    assert_eq!(history.len(), 2);
    let prior = serde_json::to_value(&history[0])?;
    assert_eq!(prior["id"], old);
    assert_eq!(prior["authority_state"], "superseded");
    assert_eq!(prior["superseded_by"], new);
    assert_eq!(prior["rule"], "Stop");
    assert_eq!(history[1], archived);
    let events: Vec<i64> =
        sqlx::query_scalar("SELECT lesson_id FROM lesson_trigger_events ORDER BY id")
            .fetch_all(&pool)
            .await?;
    assert_eq!(events, [old, new, new, new]);

    let shared: i64 = sqlx::query_scalar(
        "INSERT INTO lessons(family,scope,slug,title,body)
         VALUES ('coding','house','shared','Shared','Commons') RETURNING id",
    )
    .fetch_one(&pool)
    .await?;
    let successor = lesson(
        &north,
        json!({"slug":"shared","title":"Current","body":LESSON_BODY,"supersedes":shared}),
    )
    .await?;
    let active = search(&north, json!({})).await?;
    assert_eq!(active.len(), 1);
    assert_eq!(
        (active[0].id.get(), active[0].scope.as_str()),
        (successor, "house")
    );
    Ok(())
}
