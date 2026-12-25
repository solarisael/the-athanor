//! Semantic recall through PostgreSQL and a real loopback HTTP endpoint.
use std::{
    net::SocketAddr,
    num::NonZeroUsize,
    sync::{Arc, Mutex},
    time::Duration,
};

use akasha::EmbedClient;
use anyhow::{Context, Result, bail};
use dispatch::{HouseBackend, PgHouse, RoomIdentity};
use hearth_ids::{NonEmptyText, OperatorKey, RoomKey, Slug};
use protocol::{ClientEnvelope, RecallHit, ServerResponse as R};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};
use uuid::Uuid;

const MODEL: &str = "test:latest";
const FRUIT: &str = "Fruit grows on trees";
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
    let mut wire = BufReader::new(stream);
    let mut length = 0;

    loop {
        let mut line = String::new();
        wire.read_line(&mut line).await?;

        if line.trim().is_empty() {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse()?;
        }
    }

    let mut request = vec![0; length];
    wire.read_exact(&mut request).await?;
    let request: Value = serde_json::from_slice(&request)?;
    let input = request["input"].as_str().context("missing input")?;

    // The distant query points the same way as the fruit passage; all else is orthogonal.
    let vector = if input == format!("passage: {FRUIT}") {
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

    let reply = format!(
        "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    wire.get_mut().write_all(reply.as_bytes()).await?;
    Ok(())
}

fn client(address: SocketAddr, model: &str, timeout: Duration) -> Result<Arc<EmbedClient>> {
    Ok(Arc::new(EmbedClient::new(
        format!("http://{address}/api/embed").parse()?,
        NonEmptyText::parse(model)?,
        NonZeroUsize::new(2).context("dimensions")?,
        timeout,
    )?))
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
    sqlx::raw_sql(
        "INSERT INTO operators(operator_key,display_name) VALUES ('reader','Reader');
         INSERT INTO spirits(room,operator_key,spirit_name) VALUES ('north','reader','North')",
    )
    .execute(pool)
    .await?;
    Ok(())
}

fn house(pool: &PgPool, embed: Option<Arc<EmbedClient>>) -> Result<HouseBackend> {
    let identity = RoomIdentity {
        room: RoomKey::parse("north")?,
        operator: Some(OperatorKey::parse("reader")?),
    };
    let house = PgHouse::new(pool.clone(), identity, Slug::parse("orchard")?, [7; 32]);

    Ok(HouseBackend::Postgres(match embed {
        Some(client) => house.with_embed_client(client),
        None => house,
    }))
}

async fn ask(house: &HouseBackend, command: Value) -> Result<R> {
    let frame: ClientEnvelope = serde_json::from_value(json!({
        "meta": {"room": "north", "request_id": Uuid::new_v4()}, "command": command
    }))?;
    Ok(house.execute(&frame).await?)
}

async fn remember(house: &HouseBackend, title: &str, body: &str) -> Result<String> {
    let write = json!({"type": "remember_write", "kind": "memory",
        "scope": {"scope": "private"}, "title": title, "body": body});
    let R::RememberWrite { id } = ask(house, write).await? else {
        bail!("missing write receipt")
    };
    Ok(id)
}

async fn recall(house: &HouseBackend, query: &str) -> Result<Vec<RecallHit>> {
    let query = json!({"type": "recall_query", "query": query});
    let R::Recall { hits } = ask(house, query).await? else {
        bail!("missing recall")
    };
    Ok(hits)
}

async fn context(house: &HouseBackend, query: &str) -> Result<String> {
    let query = json!({"type": "prepare_context", "query": query, "max_bytes": 2048});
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

#[sqlx::test(migrations = false)]
async fn a_new_memory_is_found_by_meaning_alone(pool: PgPool) -> Result<()> {
    install(&pool).await?;
    let ollama = Ollama::start().await?;
    let semantic = house(&pool, Some(patient(ollama.address)?))?;
    let lexical = house(&pool, None)?;

    let fruit = remember(&semantic, "Orchard", FRUIT).await?;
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
        ("server error", 500, "{}"),
        ("redirect", 302, "{}"),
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
