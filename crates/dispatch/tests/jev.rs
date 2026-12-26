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
use giga::{Capture, Classifier, ClassifierFailure, RecallReader, RoomWorker, RunOutcome, Source, SourceRole, Store};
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
}

impl MockJev {
    async fn start() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let fault = Arc::new(Mutex::new(ModeFault::Healthy));
        let shared = fault.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let state = shared.clone();
                tokio::spawn(async move {
                    let _ = handle(stream, state).await;
                });
            }
        });
        Ok(Self { address, fault })
    }

    fn set(&self, next: ModeFault) {
        *self.fault.lock().unwrap() = next;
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

async fn handle(mut stream: TcpStream, fault: Arc<Mutex<ModeFault>>) -> Result<()> {
    let mut reader = BufReader::new(&mut stream);
    let mut content_len = 0usize;
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).await? == 0 || line == "\r\n" {
            break;
        }
        if let Some((name, val)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            content_len = val.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0u8; content_len];
    reader.read_exact(&mut body).await?;
    let parsed: Value = serde_json::from_slice(&body)?;

    let mode = *fault.lock().unwrap();
    let reply = match mode {
        ModeFault::Slow => {
            tokio::time::sleep(Duration::from_millis(350)).await;
            "{}".to_owned()
        }
        ModeFault::Malformed => json!({ "model": "jev-latest", "answers": { "bad": 1 } }).to_string(),
        ModeFault::Unauthorized => String::new(),
        ModeFault::Healthy => respond(&parsed),
    };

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
        "jev-recall.v2" => {
            for card in req["state"]["cards"].as_array().into_iter().flatten() {
                let token = card["token"].as_str().unwrap_or("").to_owned();
                let label = card["label"].as_str().unwrap_or("");
                let score = if label.contains("Signal") { 0.95 } else { 0.15 };
                answers.insert(token, json!({ "type": "noul", "noul": score }));
            }
        }
        "jev-giga.v1" => {
            let count = req["state"]["sources"].as_array().map_or(0, Vec::len);
            for i in 0..count {
                let mut probs = Map::new();
                for k in ["none", "memory", "coding_lesson", "project_lesson", "correction", "supersession"] {
                    probs.insert(k.into(), json!(if k == "coding_lesson" { 0.9 } else { 0.02 }));
                }
                answers.insert(
                    format!("kind_{i}"),
                    json!({ "type": "choice", "choice": "coding_lesson", "confidence": 0.9, "probabilities": probs }),
                );
                answers.insert(
                    format!("priority_{i}"),
                    json!({ "type": "score", "score": 0.85, "confidence": 0.9, "probabilities": { "0": 0.15, "1": 0.85 } }),
                );
                answers.insert(
                    format!("durability_{i}"),
                    json!({ "type": "score", "score": 0.9, "confidence": 0.9, "probabilities": { "0": 0.1, "1": 0.9 } }),
                );
            }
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
    let mock = MockJev::start().await?;
    let identity = RoomIdentity {
        room: RoomKey::parse("north")?,
        operator: Some(OperatorKey::parse("reader")?),
    };
    let pg = PgHouse::new(pool.clone(), identity, Slug::parse("orchard")?, [9; 32])
        .with_jev_client(Some(mock.client(150, 1500)?));
    let house = HouseBackend::Postgres(pg);

    for (title, body) in [
        ("Lighthouse Noise", "lighthouse unrelated chatter about nothing"),
        ("Lighthouse Signal", "lighthouse invariant: never drop pre-retrieval fence"),
    ] {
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
    assert!(text.contains("Turn (Work):"), "expected Jev-judged Work mode, got:\n{text}");
    assert!(text.contains("Lighthouse Signal"), "expected Signal kept, got:\n{text}");
    assert!(!text.contains("Lighthouse Noise"), "expected Noise filtered out by Jev, got:\n{text}");

    // 2. Timeout injection: Jev exceeds 150ms -> transparent fallback to local baseline (both hits survive).
    mock.set(ModeFault::Slow);
    let R::ContextPrepared { text: fallback } = ask(
        &house,
        json!({ "type": "prepare_context", "query": "lighthouse", "max_bytes": 2048 }),
    )
    .await?
    else {
        bail!("prepare_context fallback failed");
    };
    assert!(fallback.contains("Turn (Conversation):"), "expected deterministic Auto fallback, got:\n{fallback}");
    assert!(fallback.contains("Lighthouse Signal"));
    assert!(fallback.contains("Lighthouse Noise"));

    // 3. Jev scores "Noise" at 0.15, but a query that names it still gets it.
    mock.set(ModeFault::Healthy);
    let R::ContextPrepared { text: named } = ask(
        &house,
        json!({ "type": "prepare_context", "query": "what was lighthouse noise about", "max_bytes": 2048 }),
    )
    .await?
    else {
        bail!("prepare_context failed");
    };
    assert!(named.contains("Lighthouse Noise"), "{named}");
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn jev_giga_worker_grounds_candidates_and_never_loses_an_event_to_the_provider(pool: PgPool) -> Result<()> {
    install(&pool).await?;
    let mock = MockJev::start().await?;
    let client = mock.client(500, 1500)?;
    let store = Store::new(pool.clone());
    let room = RoomKey::parse("north")?;

    let ok_text = "Always keep pre-retrieval SQL fences ahead of scoring.";
    let src_ok = Source {
        id: NonEmptyText::parse("turn-1")?,
        role: SourceRole::User,
        sha256: Sha256Hex::parse(format!("{:x}", Sha256::digest(ok_text.as_bytes())))?,
        text: ok_text.to_owned(),
    };
    store
        .capture(
            &room,
            &Capture {
                session: NonEmptyText::parse("sess-1")?,
                key: NonEmptyText::parse("ev-1")?,
                sources: vec![src_ok],
            },
        )
        .await?;

    let mut worker = RoomWorker::new(room.clone(), Duration::from_secs(5));
    worker.transition(GigaWorkerEvent::Enable)?;
    let judge = GigaJudge::new(Some(client.as_ref()), &Fallback);
    let outcome = worker.run_once(&store, &EmptyRecall, &judge).await?;
    assert!(matches!(
        outcome,
        RunOutcome::Settled {
            state: GigaQueueState::Done,
            failure: None,
            ..
        }
    ));
    let candidates = store.candidates(giga::Scope::Room(&room), None, None, NonZeroU16::new(10).unwrap()).await?;
    assert_eq!(candidates.len(), 1);
    assert!(candidates[0].summary.starts_with("[coding_lesson] "));

    // 2. Each provider failure settles the event locally on its first attempt.
    let faults = [ModeFault::Malformed, ModeFault::Unauthorized, ModeFault::Slow];
    let impatient = mock.client(100, 100)?;
    let judge = GigaJudge::new(Some(impatient.as_ref()), &Fallback);

    for (index, fault) in faults.into_iter().enumerate() {
        mock.set(fault);
        let text = format!("Provider failure {index}.");
        let source = Source {
            id: NonEmptyText::parse(format!("failure-{index}"))?,
            role: SourceRole::User,
            sha256: Sha256Hex::parse(format!("{:x}", Sha256::digest(text.as_bytes())))?,
            text,
        };
        let capture = Capture {
            session: NonEmptyText::parse("sess-1")?,
            key: NonEmptyText::parse(format!("failure-{index}"))?,
            sources: vec![source],
        };
        let event = store.capture(&room, &capture).await?;
        let outcome = worker.run_once(&store, &EmptyRecall, &judge).await?;
        assert!(matches!(outcome, RunOutcome::Settled { failure: None, .. }), "{outcome:?}");
        let status = store.event_status(&room, event).await?;
        assert_eq!((status.state, status.attempts), (GigaQueueState::Done, 1));
    }
    let candidates = store.candidates(giga::Scope::Room(&room), None, None, NonZeroU16::new(10).unwrap()).await?;
    let local = candidates.iter().filter(|row| row.summary == "classified locally");
    assert_eq!(local.count(), 3);
    Ok(())
}
