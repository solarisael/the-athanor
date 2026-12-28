//! End-to-end PostgreSQL proof for TypeSafe/Jev seams:
//! 1) `prepare_context` mode judgment + recall rerank + timeout fallback
//! 2) `giga::RoomWorker` + `GigaJudge` grounded candidates + local fallback on provider failure
use std::{
    net::SocketAddr,
    num::NonZeroU16,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Result, bail};
use dispatch::{HouseBackend, PgHouse, RoomIdentity};
use giga::{
    Capture, Classifier, ClassifierFailure, RecallReader, RoomWorker, RunOutcome, Source,
    SourceRole, Store,
};
use hearth::machines::giga::{GigaQueueState, GigaWorkerEvent};
use hearth_ids::{NonEmptyText, OperatorKey, RoomKey, Sha256Hex, Slug};
use jev_client::{GigaJudge, JevClient};
use protocol::{ClientEnvelope, ServerResponse as R};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::mpsc,
};
use uuid::Uuid;

#[derive(Clone, Copy)]
enum ModeFault {
    Healthy,
    Slow,
    Malformed,
    Unauthorized,
}

struct MockJev {
    address: SocketAddr,
    fault: Arc<Mutex<ModeFault>>,
    received: mpsc::UnboundedReceiver<Value>,
}

impl MockJev {
    async fn start() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let fault = Arc::new(Mutex::new(ModeFault::Healthy));
        let shared = fault.clone();
        let (send, received) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let state = shared.clone();
                let send = send.clone();
                tokio::spawn(async move {
                    let _ = handle(stream, state, send).await;
                });
            }
        });
        Ok(Self {
            address,
            fault,
            received,
        })
    }

    fn set(&self, next: ModeFault) {
        *self.fault.lock().unwrap() = next;
    }

    fn take(&mut self, schema: &str) -> Value {
        let request = self
            .received
            .try_recv()
            .expect("missing authenticated Jev POST");
        assert_eq!(request["model"], "jev-latest");
        assert_eq!(request["state"]["schemaVersion"], schema);
        request
    }

    fn expect_mode(&mut self, query: &str) {
        let request = self.take("jev-mode.v1");
        assert_eq!(request["state"]["query"], query);
        assert_eq!(request["questions"]["mode"]["type"], "choice");
    }

    fn expect_rerank(&mut self, query: &str, memories: &[(&str, &str)]) {
        let request = self.take("jev-recall.v2");
        assert_eq!(request["state"]["query"], query);
        let cards = request["state"]["cards"].as_array().unwrap();
        assert_eq!(cards.len(), memories.len());
        for &(title, excerpt) in memories {
            let card = cards
                .iter()
                .find(|card| card["label"] == title)
                .unwrap_or_else(|| panic!("missing {title} in {cards:?}"));
            assert_eq!(card["text"], excerpt);
            let token = card["token"].as_str().unwrap();
            assert_eq!(request["questions"][token]["type"], "noul");
        }
        assert!(self.received.is_empty());
    }

    fn expect_giga(&mut self, text: &str) {
        let request = self.take("jev-giga.v1");
        assert_eq!(request["state"]["sources"].as_array().unwrap().len(), 1);
        assert_eq!(request["state"]["sources"][0]["text"], text);
        let questions = &request["questions"];
        assert_eq!(questions["kind_0"]["type"], "choice");
        assert_eq!(questions["priority_0"]["type"], "score");
        assert_eq!(questions["durability_0"]["type"], "score");
        assert!(self.received.is_empty());
    }

    fn client(&self, turn_ms: u64, giga_ms: u64) -> Result<Arc<JevClient>> {
        Ok(Arc::new(
            JevClient::new(
                format!("http://{}/v1/systemone", self.address).parse()?,
                "sk-pg-trial-token".to_owned(),
                NonEmptyText::parse("jev-latest")?,
                Duration::from_millis(turn_ms),
                Duration::from_millis(giga_ms),
            )
            .map_err(|e| anyhow::anyhow!("jev init failed: {e:?}"))?,
        ))
    }
}

async fn handle(
    mut stream: TcpStream,
    fault: Arc<Mutex<ModeFault>>,
    send: mpsc::UnboundedSender<Value>,
) -> Result<()> {
    let mut reader = BufReader::new(&mut stream);
    let mut content_len = 0usize;
    let mut authorized = false;
    let mut line = String::new();
    reader.read_line(&mut line).await?;
    if !line.starts_with("POST /v1/systemone HTTP/") {
        bail!("unexpected Jev route");
    }
    loop {
        line.clear();
        if reader.read_line(&mut line).await? == 0 || line == "\r\n" {
            break;
        }
        if let Some((name, val)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_len = val.trim().parse()?;
            } else if name.eq_ignore_ascii_case("authorization") {
                authorized = val.trim() == "Bearer sk-pg-trial-token";
            }
        }
    }
    if !authorized {
        bail!("missing Jev authorization");
    }
    let mut body = vec![0u8; content_len];
    reader.read_exact(&mut body).await?;
    let parsed: Value = serde_json::from_slice(&body)?;

    let mode = *fault.lock().unwrap();
    let reply = match mode {
        ModeFault::Malformed => {
            json!({ "model": "jev-latest", "answers": { "bad": 1 } }).to_string()
        }
        ModeFault::Unauthorized => String::new(),
        ModeFault::Healthy | ModeFault::Slow => respond(&parsed),
    };
    send.send(parsed)?;
    if matches!(mode, ModeFault::Slow) {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }

    let status = match mode {
        ModeFault::Unauthorized => "401 Unauthorized",
        _ => "200 OK",
    };
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        reply.len(),
        reply
    );
    stream.write_all(response.as_bytes()).await?;
    stream.flush().await?;
    Ok(())
}

fn respond(req: &Value) -> String {
    let schema = req["state"]["schemaVersion"].as_str().unwrap_or("");
    let mut answers = Map::new();
    match schema {
        "jev-mode.v1" => {
            answers.insert(
                "mode".into(),
                json!({
                    "type": "choice",
                    "choice": "work",
                    "confidence": 0.92,
                    "probabilities": { "conversation": 0.04, "work": 0.92, "mixed": 0.03, "quiet": 0.01 }
                }),
            );
        }
        "jev-project.v1" => {
            answers.insert(
                "project".into(),
                json!({
                    "type":"choice", "choice":"quay", "confidence":0.9,
                    "probabilities":{"quay":0.9, "island":0.05, "same":0.03, "none":0.02}
                }),
            );
        }
        "jev-recall.v2" => {
            for card in req["state"]["cards"].as_array().into_iter().flatten() {
                let token = card["token"].as_str().unwrap_or("").to_owned();
                let label = card["label"].as_str().unwrap_or("");
                let score = if label.contains("Signal") { 0.95 } else { 0.15 };
                answers.insert(token, json!({ "type": "noul", "noul": score }));
            }
        }
        "jev-giga.v1" => {
            return json!({
                "model": "jev-latest",
                "answers": {
                    "kind_0": {
                        "type": "choice", "choice": "coding_lesson", "confidence": 0.9,
                        "probabilities": {
                            "none": 0.02, "memory": 0.02, "coding_lesson": 0.9,
                            "project_lesson": 0.02, "correction": 0.02, "supersession": 0.02
                        }
                    },
                    "priority_0": { "type": "score", "score": 0.85, "confidence": 0.9, "probabilities": { "0": 0.15, "1": 0.85 } },
                    "durability_0": { "type": "score", "score": 0.9, "confidence": 0.9, "probabilities": { "0": 0.1, "1": 0.9 } }
                }
            }).to_string();
        }
        _ => {}
    }
    json!({ "model": "jev-latest", "answers": answers }).to_string()
}

async fn install(pool: &PgPool) -> Result<()> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await?;
    akasha::install(pool).await?;
    insula::install(pool).await?;
    lessons::install(pool).await?;
    Store::new(pool.clone()).install().await?;
    sqlx::raw_sql(
        "INSERT INTO operators(operator_key,display_name) VALUES ('reader','Reader');
         INSERT INTO spirits(room,operator_key,spirit_name) VALUES ('north','reader','North')",
    )
    .execute(pool)
    .await?;
    Ok(())
}

async fn ask(house: &HouseBackend, command: Value) -> Result<R> {
    let frame: ClientEnvelope = serde_json::from_value(json!({
        "meta": {"room": "north", "request_id": Uuid::new_v4()}, "command": command
    }))?;
    Ok(house.execute(&frame).await?)
}

#[path = "jev/projects.rs"]
mod projects;
struct EmptyRecall;
impl RecallReader for EmptyRecall {
    async fn known_memory(
        &self,
        _room: &RoomKey,
        _event_id: i64,
    ) -> std::result::Result<Vec<NonEmptyText<1024>>, ClassifierFailure> {
        Ok(Vec::new())
    }
}

struct Fallback;
impl Classifier for Fallback {
    async fn classify(
        &self,
        sources: &[Source],
        _known: &[NonEmptyText<1024>],
    ) -> std::result::Result<Vec<giga::CandidateDraft>, ClassifierFailure> {
        Ok(vec![giga::CandidateDraft {
            summary: NonEmptyText::parse("classified locally").unwrap(),
            proof_ids: vec![sources[0].id.clone()],
        }])
    }
}

#[sqlx::test(migrations = false)]
async fn jev_prepare_context_reranks_and_falls_back_on_timeout(pool: PgPool) -> Result<()> {
    install(&pool).await?;
    let mut mock = MockJev::start().await?;
    let identity = RoomIdentity {
        room: RoomKey::parse("north")?,
        operator: Some(OperatorKey::parse("reader")?),
    };
    let pg = PgHouse::new(pool.clone(), identity, Slug::parse("orchard")?, [9; 32])
        .with_jev_client(Some(mock.client(300, 1500)?));
    let house = HouseBackend::Postgres(pg);

    let memories = [
        (
            "Lighthouse Noise",
            "lighthouse unrelated chatter about nothing",
        ),
        (
            "Lighthouse Signal",
            "lighthouse invariant: never drop pre-retrieval fence",
        ),
        ("Lighthouse Static", "lighthouse old radio schedule"),
    ];
    for (title, body) in memories {
        let R::RememberWrite { .. } = ask(
            &house,
            json!({
                "type": "remember_write",
                "kind": "memory",
                "scope": { "scope": "private" },
                "title": title,
                "body": body,
            }),
        )
        .await?
        else {
            bail!("remember failed");
        };
    }

    // 1. Healthy Jev: Auto mode judged as Work + Signal kept + Noise dropped (<0.5).
    let R::ContextPrepared { text } = ask(
        &house,
        json!({ "type": "prepare_context", "query": "lighthouse", "max_bytes": 2048 }),
    )
    .await?
    else {
        bail!("prepare_context failed");
    };
    mock.expect_mode("lighthouse");
    mock.expect_rerank("lighthouse", &memories);
    assert!(
        text.contains("Turn (Work):"),
        "expected Jev-judged Work mode, got:\n{text}"
    );
    assert!(
        text.contains("Lighthouse Signal"),
        "expected Signal kept, got:\n{text}"
    );
    assert!(
        !text.contains("Lighthouse Noise"),
        "expected Noise filtered out by Jev, got:\n{text}"
    );
    assert!(!text.contains("Lighthouse Static"), "{text}");

    // A late valid mode answer leaves no budget to rerank the local baseline.
    mock.set(ModeFault::Slow);
    let R::ContextPrepared { text: fallback } = ask(
        &house,
        json!({ "type": "prepare_context", "query": "lighthouse", "max_bytes": 2048 }),
    )
    .await?
    else {
        bail!("prepare_context fallback failed");
    };
    mock.expect_mode("lighthouse");
    assert!(
        mock.received.is_empty(),
        "reranked after exhausting the turn"
    );
    assert!(
        fallback.contains("Turn (Conversation):"),
        "expected deterministic Auto fallback, got:\n{fallback}"
    );
    for (title, _) in memories {
        assert!(fallback.contains(title), "{fallback}");
    }

    // Only the named low-scoring hit survives alongside Signal.
    mock.set(ModeFault::Healthy);
    let query = "what was lighthouse noise about";
    let R::ContextPrepared { text: named } = ask(
        &house,
        json!({ "type": "prepare_context", "query": query, "max_bytes": 2048 }),
    )
    .await?
    else {
        bail!("prepare_context failed");
    };
    mock.expect_mode(query);
    mock.expect_rerank(query, &memories);
    assert!(named.contains("Lighthouse Signal"), "{named}");
    assert!(named.contains("Lighthouse Noise"), "{named}");
    assert!(!named.contains("Lighthouse Static"), "{named}");
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn jev_giga_worker_grounds_candidates_and_never_loses_an_event_to_the_provider(
    pool: PgPool,
) -> Result<()> {
    install(&pool).await?;
    let mut mock = MockJev::start().await?;
    let client = mock.client(500, 300)?;
    let store = Store::new(pool.clone());
    let room = RoomKey::parse("north")?;
    let mut worker = RoomWorker::new(room.clone(), Duration::from_secs(5));
    worker.transition(GigaWorkerEvent::Enable)?;
    let judge = GigaJudge::new(Some(client.as_ref()), &Fallback);

    let cases = [
        (
            ModeFault::Healthy,
            "turn-1",
            "Always keep pre-retrieval SQL fences ahead of scoring.",
        ),
        (
            ModeFault::Malformed,
            "turn-2",
            "Keep a local copy of the manifest.",
        ),
        (
            ModeFault::Unauthorized,
            "turn-3",
            "Record a reason for every refusal.",
        ),
        (ModeFault::Slow, "turn-4", "Never retry a completed write."),
    ];
    let mut expected = Vec::new();
    for (fault, id, text) in cases {
        mock.set(fault);
        let capture = Capture {
            session: NonEmptyText::parse("sess-1")?,
            key: NonEmptyText::parse(format!("event-{id}"))?,
            sources: vec![Source {
                id: NonEmptyText::parse(id)?,
                role: SourceRole::User,
                sha256: Sha256Hex::parse(format!("{:x}", Sha256::digest(text.as_bytes())))?,
                text: text.to_owned(),
            }],
        };
        let event = store.capture(&room, &capture).await?;
        let outcome = worker.run_once(&store, &EmptyRecall, &judge).await?;
        mock.expect_giga(text);
        assert!(
            matches!(
                outcome,
                RunOutcome::Settled {
                    event_id,
                    state: GigaQueueState::Done,
                    failure: None,
                    ..
                } if event_id == event
            ),
            "{outcome:?}"
        );
        let status = store.event_status(&room, event).await?;
        assert_eq!((status.state, status.attempts), (GigaQueueState::Done, 1));
        let summary = match fault {
            ModeFault::Healthy => format!("[coding_lesson] {text}"),
            _ => "classified locally".to_owned(),
        };
        expected.push((event, id, summary));
    }

    let candidates = store
        .candidates(
            giga::Scope::Room(&room),
            None,
            None,
            NonZeroU16::new(10).unwrap(),
        )
        .await?;
    assert_eq!(candidates.len(), expected.len());
    for (event, id, summary) in expected {
        let row = candidates
            .iter()
            .find(|row| row.event_id == Some(event))
            .unwrap_or_else(|| panic!("no candidate for event {event}"));
        assert_eq!(row.proof_ids, [id]);
        assert_eq!(row.summary, summary, "event {event}");
    }
    Ok(())
}
