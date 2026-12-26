use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::post,
};
use giga::{CandidateDraft, Classifier, ClassifierFailure, Source, SourceRole};
use hearth_ids::{NonEmptyText, Sha256Hex};
use jev_client::{GigaJudge, JevClient, TransportError, apply_mode, refine_cards, refine_hits};
use presence::{LessonCard, Mode, RecallProfile, recall::Intent};
use protocol::RecallHit;
use serde_json::{Map, Value, json};
use tokio::net::TcpListener;
use url::Url;

type Handler =
    Arc<dyn Fn(HeaderMap, Value) -> (StatusCode, Vec<(String, String)>, String) + Send + Sync>;

async fn spawn_mock(handler: Handler) -> (Url, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_clone = calls.clone();
    let app = Router::new()
        .route(
            "/v1/systemone",
            post(
                |State((h, c)): State<(Handler, Arc<AtomicUsize>)>,
                 headers: HeaderMap,
                 body: String| async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    let parsed: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    let (status, extra_headers, resp) = h(headers, parsed);
                    let mut builder = axum::response::Response::builder().status(status);
                    for (k, v) in extra_headers {
                        builder = builder.header(k, v);
                    }
                    builder.body(axum::body::Body::from(resp)).unwrap()
                },
            ),
        )
        .with_state((handler, calls_clone));

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (
        Url::parse(&format!("http://{addr}/v1/systemone")).unwrap(),
        calls,
    )
}

fn client_for(url: Url, turn_ms: u64, giga_ms: u64) -> JevClient {
    JevClient::new(
        url,
        "sk-test-token-9999".to_owned(),
        NonEmptyText::parse("jev-latest").unwrap(),
        Duration::from_millis(turn_ms),
        Duration::from_millis(giga_ms),
    )
    .unwrap()
}

fn source(id: &str, role: SourceRole, text: &str) -> Source {
    Source {
        id: NonEmptyText::parse(id).unwrap(),
        role,
        sha256: Sha256Hex::parse("a".repeat(64)).unwrap(),
        text: text.to_owned(),
    }
}

fn hit(id: &str, title: &str, excerpt: &str) -> RecallHit {
    RecallHit {
        amendments: Vec::new(),
        neighbors: Vec::new(),
        id: id.to_owned(),
        title: title.to_owned(),
        excerpt: excerpt.to_owned(),
        score: 0.5,
    }
}

fn kind_choice(picked: &str) -> Value {
    let mut probs = Map::new();
    for k in [
        "none",
        "memory",
        "coding_lesson",
        "project_lesson",
        "correction",
        "supersession",
    ] {
        probs.insert(k.to_owned(), json!(if k == picked { 0.9 } else { 0.02 }));
    }
    json!({
        "type": "choice",
        "choice": picked,
        "confidence": 0.9,
        "probabilities": probs,
    })
}

fn score_ans(val: f64) -> Value {
    json!({
        "type": "score",
        "score": val,
        "confidence": 0.9,
        "probabilities": { "0": 1.0 - val, "1": val },
    })
}

struct StubFallback;
impl Classifier for StubFallback {
    async fn classify(
        &self,
        sources: &[Source],
        _known: &[NonEmptyText<1024>],
    ) -> Result<Vec<CandidateDraft>, ClassifierFailure> {
        Ok(vec![CandidateDraft {
            summary: NonEmptyText::parse("fallback-used").unwrap(),
            proof_ids: vec![sources[0].id.clone()],
        }])
    }
}

#[tokio::test]
async fn giga_classifier_grounds_valid_drafts_and_checks_bearer() {
    let (url, calls) = spawn_mock(Arc::new(|headers, body| {
        assert_eq!(
            headers.get("authorization").and_then(|v| v.to_str().ok()),
            Some("Bearer sk-test-token-9999")
        );
        assert_eq!(body["model"], "jev-latest");
        assert_eq!(body["state"]["sources"].as_array().unwrap().len(), 2);
        let resp = json!({
            "model": "jev-latest",
            "answers": {
                "kind_0": kind_choice("coding_lesson"),
                "priority_0": score_ans(0.85),
                "durability_0": score_ans(0.90),
                "kind_1": kind_choice("none"),
                "priority_1": score_ans(0.20),
                "durability_1": score_ans(0.10),
            }
        });
        // Also verify UTF-8 BOM stripping.
        (StatusCode::OK, vec![], format!("\u{feff}{resp}"))
    }))
    .await;

    let client = client_for(url, 1500, 3000);
    let sources = vec![
        source(
            "src-1",
            SourceRole::User,
            "Never bypass SQL pre-retrieval fences.",
        ),
        source(
            "src-a",
            SourceRole::Assistant,
            "Assistant line must be skipped.",
        ),
        source("src-2", SourceRole::User, "lol ok"),
    ];
    let judge = GigaJudge::new(Some(&client), &StubFallback);
    let drafts = judge.classify(&sources, &[]).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(drafts.len(), 1);
    assert!(drafts[0].summary.as_str().starts_with("[coding_lesson] "));
    assert_eq!(drafts[0].proof_ids, vec![sources[0].id.clone()]);
}

#[tokio::test]
async fn giga_judge_uses_local_fallback_when_disabled() {
    let sources = vec![source("src-1", SourceRole::User, "Remember this rule.")];
    let judge = GigaJudge::new(None, &StubFallback);
    let drafts = judge.classify(&sources, &[]).await.unwrap();
    assert_eq!(drafts[0].summary.as_str(), "fallback-used");
}

#[tokio::test]
async fn giga_reports_redirect_oversize_and_uncalibrated_answers() {
    // 1. A redirect is never followed.
    let (url, _) = spawn_mock(Arc::new(|_, _| {
        (
            StatusCode::FOUND,
            vec![("location".to_owned(), "http://127.0.0.1:1/steal".to_owned())],
            String::new(),
        )
    }))
    .await;
    let err = client_for(url, 500, 1000)
        .classify_giga(&[source("s1", SourceRole::User, "keep this")], &[])
        .await
        .err()
        .unwrap();
    assert_eq!(err, TransportError::HttpStatus(302));

    // 2. Unavailable.
    let (url, _) = spawn_mock(Arc::new(|_, _| {
        (StatusCode::SERVICE_UNAVAILABLE, vec![], String::new())
    }))
    .await;
    let err = client_for(url, 500, 1000)
        .classify_giga(&[source("s1", SourceRole::User, "keep this")], &[])
        .await
        .err()
        .unwrap();
    assert_eq!(err, TransportError::HttpStatus(503));

    // 3. A response over 64 KiB.
    let (url, _) = spawn_mock(Arc::new(|_, _| {
        (StatusCode::OK, vec![], "x".repeat(70_000))
    }))
    .await;
    let err = client_for(url, 500, 1000)
        .classify_giga(&[source("s1", SourceRole::User, "keep this")], &[])
        .await
        .err()
        .unwrap();
    assert_eq!(err, TransportError::Oversize);

    // 4. A choice that is not the most probable one.
    let (url, _) = spawn_mock(Arc::new(|_, _| {
        let mut probs = Map::new();
        for k in ["none", "memory", "coding_lesson", "project_lesson", "correction", "supersession"] {
            probs.insert(k.to_owned(), json!(if k == "none" { 0.85 } else { 0.03 }));
        }
        let resp = json!({
            "model": "jev-latest",
            "answers": {
                "kind_0": { "type": "choice", "choice": "memory", "confidence": 0.9, "probabilities": probs },
                "priority_0": score_ans(0.9),
                "durability_0": score_ans(0.9),
            }
        });
        (StatusCode::OK, vec![], resp.to_string())
    }))
    .await;
    let err = client_for(url, 500, 1000)
        .classify_giga(&[source("s1", SourceRole::User, "keep this")], &[])
        .await
        .err()
        .unwrap();
    assert_eq!(err, TransportError::Malformed);
}

#[tokio::test]
async fn the_largest_legal_evidence_fits_the_packet_and_strips_controls() {
    let (url, _) = spawn_mock(Arc::new(|_, body| {
        assert!(
            body.to_string().len() <= 32_768,
            "{}",
            body.to_string().len()
        );
        assert!(!body.to_string().contains("\\u001b"));
        let count = body["state"]["sources"].as_array().unwrap().len();
        let mut answers = Map::new();
        for i in 0..count {
            answers.insert(format!("kind_{i}"), kind_choice("memory"));
            answers.insert(format!("priority_{i}"), score_ans(0.8));
            answers.insert(format!("durability_{i}"), score_ans(0.8));
        }
        (
            StatusCode::OK,
            vec![],
            json!({ "model": "jev-latest", "answers": answers }).to_string(),
        )
    }))
    .await;

    let client = client_for(url, 1500, 3000);
    for unit in ["🔥", "\"", "\\", "\n!", "漢", "\u{1b}[31mred"] {
        let heavy = unit.repeat(2000);
        let known = vec![NonEmptyText::parse("🔥".repeat(1024)).unwrap(); 8];
        let sources: Vec<Source> = (0..8)
            .map(|i| {
                let id = format!("{i}{}", "🔥".repeat(255));
                source(&id, SourceRole::User, &format!("{i}:{heavy}"))
            })
            .collect();
        let drafts = client.classify_giga(&sources, &known).await.unwrap();
        assert_eq!(drafts.len(), 8, "{unit:?}");
        assert_eq!(drafts[7].proof_ids, [sources[7].id.clone()]);
    }
}

#[tokio::test]
async fn every_provider_failure_falls_back_to_the_local_classifier() {
    let sources = [source("s1", SourceRole::User, "keep this")];
    for status in [302, 307, 400, 401, 403, 404, 408, 429, 500, 503, 200] {
        let (url, calls) = spawn_mock(Arc::new(move |_, _| {
            let status = StatusCode::from_u16(status).unwrap();
            (status, vec![], "<html>captive portal</html>".to_owned())
        }))
        .await;
        let client = client_for(url, 500, 1000);
        let judge = GigaJudge::new(Some(&client), &StubFallback);
        let drafts = judge.classify(&sources, &[]).await.unwrap();
        assert_eq!(drafts[0].summary.as_str(), "fallback-used", "{status}");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    let refused = client_for(Url::parse("http://127.0.0.1:1/v1").unwrap(), 500, 1000);
    let judge = GigaJudge::new(Some(&refused), &StubFallback);
    let drafts = judge.classify(&sources, &[]).await.unwrap();
    assert_eq!(drafts[0].summary.as_str(), "fallback-used");
}

/// Answers every mode question with Work, and every card with `score`, after `delay`.
async fn turn_mock(score: f64, delay: Duration) -> (JevClient, Arc<Mutex<Vec<Value>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let app = Router::new().route(
        "/v1/systemone",
        post(move |body: String| async move {
            let body: Value = serde_json::from_str(&body).unwrap();
            let mut answers = Map::new();
            for card in body["state"]["cards"].as_array().into_iter().flatten() {
                let token = card["token"].as_str().unwrap().to_owned();
                answers.insert(token, json!({ "type": "noul", "noul": score }));
            }
            if answers.is_empty() {
                let probabilities =
                    json!({ "conversation": 0.05, "work": 0.88, "mixed": 0.05, "quiet": 0.02 });
                answers.insert(
                    "mode".into(),
                    json!({ "type": "choice", "choice": "work", "confidence": 0.88, "probabilities": probabilities }),
                );
            }
            log.lock().unwrap().push(body);
            tokio::time::sleep(delay).await;
            json!({ "model": "jev-latest", "answers": answers }).to_string()
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/systemone", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (client_for(Url::parse(&url).unwrap(), 400, 400), seen)
}

#[tokio::test]
async fn named_hits_survive_a_low_score_and_nothing_useful_keeps_the_baseline() {
    let hits = || {
        vec![
            hit("7", "Tide table", "low water at six"),
            hit("8", "Zephyr Lantern Protocol", "the code word"),
            hit("canon:3", "Wren Obelisk", "north field"),
        ]
    };
    let ids = |hits: &[RecallHit]| hits.iter().map(|h| h.id.clone()).collect::<Vec<_>>();

    let (client, _) = turn_mock(0.49, Duration::ZERO).await;
    let kept = refine_hits(Some(client.turn()), "something else", hits()).await;
    assert_eq!(ids(&kept), ["7", "8", "canon:3"]);
    let cards: Vec<LessonCard> = vec![(1, "one".into(), None), (2, "two".into(), None)];
    assert_eq!(
        refine_cards(Some(client.turn()), "query", cards.clone()).await,
        cards
    );

    // Only the named hit scores low here.
    let (url, _) = spawn_mock(Arc::new(|_, body| {
        let mut answers = Map::new();
        for card in body["state"]["cards"].as_array().unwrap() {
            let score = if card["label"] == "Tide table" {
                0.9
            } else {
                0.1
            };
            let token = card["token"].as_str().unwrap().to_owned();
            answers.insert(token, json!({ "type": "noul", "noul": score }));
        }
        let reply = json!({ "model": "jev-latest", "answers": answers });
        (StatusCode::OK, vec![], reply.to_string())
    }))
    .await;
    let client = client_for(url, 1000, 1000);
    for (query, expected) in [
        ("zephyr lantern protocol", vec!["8", "7"]),
        ("What is the Zephyr Lantern Protocol?", vec!["8", "7"]),
        ("Wren Obelisk", vec!["canon:3", "7"]),
        ("open #8 please", vec!["8", "7"]),
        ("Tide table", vec!["7"]),
        ("zephyr lanterns", vec!["7"]),
    ] {
        let kept = refine_hits(Some(client.turn()), query, hits()).await;
        assert_eq!(ids(&kept), expected, "{query}");
    }
}

#[tokio::test]
async fn jev_judges_corrections_before_the_original_text() {
    let (client, seen) = turn_mock(0.9, Duration::ZERO).await;
    let mut gate = hit("1", "Harbor gate", "The gate closes at six.");
    gate.amendments = vec![
        "It closes at eight.".into(),
        "It closes at \u{1b}[1mnine.".into(),
    ];
    refine_hits(Some(client.turn()), "when does it close", vec![gate]).await;
    assert_eq!(
        seen.lock().unwrap()[0]["state"]["cards"][0]["text"],
        "Correction: It closes at [1mnine. | It closes at eight.\nOriginal: The gate closes at six."
    );
}

#[tokio::test]
async fn mode_is_judged_only_when_the_answer_matters() {
    let (client, seen) = turn_mock(0.9, Duration::ZERO).await;
    let auto = RecallProfile::default;
    let task = || RecallProfile {
        intent: Intent::TechnicalProject,
        ..auto()
    };
    let fixed = |mode| RecallProfile {
        requested: Some(mode),
        ..auto()
    };

    for (mut profile, query) in [
        (auto(), "ok"),
        (auto(), "thanks!"),
        (auto(), "..."),
        (task(), "fix the lantern"),
        (fixed(Mode::Quiet), "where is the lamp"),
        (fixed(Mode::Work), "where is the lamp"),
        (fixed(Mode::Conversation), "where is the lamp"),
    ] {
        apply_mode(&mut Some(client.turn()), &mut profile, query).await;
        assert_eq!(profile.judged, None, "{query}");
    }
    assert!(seen.lock().unwrap().is_empty());

    let mut profile = auto();
    apply_mode(&mut Some(client.turn()), &mut profile, "where is the lamp").await;
    assert_eq!(profile.judged, Some(Mode::Work));
}

#[tokio::test]
async fn mode_and_rerank_share_one_turn_budget() {
    // Each answer alone fits the 400 ms budget. Both together do not.
    let (client, seen) = turn_mock(0.9, Duration::from_millis(250)).await;
    let mut judge = Some(client.turn());
    let mut profile = RecallProfile::default();
    let started = std::time::Instant::now();
    apply_mode(&mut judge, &mut profile, "where is the lamp").await;
    assert_eq!(profile.judged, Some(Mode::Work));
    let hits = vec![hit("1", "a", "b"), hit("2", "c", "d")];
    let kept = refine_hits(judge, "where is the lamp", hits.clone()).await;
    assert_eq!(kept, hits);
    assert!(
        started.elapsed() < Duration::from_millis(550),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(seen.lock().unwrap().len(), 2);

    // A mode call that spends everything leaves no rerank request at all.
    let (client, seen) = turn_mock(0.9, Duration::from_secs(5)).await;
    let mut judge = Some(client.turn());
    apply_mode(
        &mut judge,
        &mut RecallProfile::default(),
        "where is the lamp",
    )
    .await;
    assert_eq!(
        refine_hits(judge, "where is the lamp", hits.clone()).await,
        hits
    );
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn apply_mode_sets_judged_for_auto_and_skips_explicit_requests() {
    let (url, calls) = spawn_mock(Arc::new(|_, _| {
        let resp = json!({
            "model": "jev-latest",
            "answers": {
                "mode": {
                    "type": "choice",
                    "choice": "work",
                    "confidence": 0.88,
                    "probabilities": { "conversation": 0.05, "work": 0.88, "mixed": 0.05, "quiet": 0.02 }
                }
            }
        });
        (StatusCode::OK, vec![], resp.to_string())
    }))
    .await;

    let client = client_for(url, 1000, 2000);

    // Explicit mode must not hit network.
    let mut explicit = RecallProfile {
        requested: Some(Mode::Quiet),
        ..RecallProfile::default()
    };
    apply_mode(&mut Some(client.turn()), &mut explicit, "debug the router").await;
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(explicit.judged, None);

    // Auto mode gets judged.
    let mut auto = RecallProfile::default();
    apply_mode(
        &mut Some(client.turn()),
        &mut auto,
        "something feels weird in host",
    )
    .await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(auto.judged, Some(Mode::Work));
}

#[tokio::test]
async fn refine_hits_and_cards_reorder_and_fallback_cleanly_on_timeout() {
    let (url, _) = spawn_mock(Arc::new(|_, body| {
        let cards = body["state"]["cards"].as_array().unwrap();
        let mut answers = Map::new();
        for (i, card) in cards.iter().enumerate() {
            let token = card["token"].as_str().unwrap().to_owned();
            // Reverse preference: index 0 noise (0.2), index 1 medium (0.6), index 2 highest (0.95).
            let score = match i {
                0 => 0.2,
                1 => 0.6,
                _ => 0.95,
            };
            answers.insert(token, json!({ "type": "noul", "noul": score }));
        }
        (
            StatusCode::OK,
            vec![],
            json!({ "model": "jev-latest", "answers": answers }).to_string(),
        )
    }))
    .await;

    let client = client_for(url, 1000, 2000);
    let hits = vec![
        hit("1", "noise", "irrelevant"),
        hit("2", "medium", "useful"),
        hit("3", "best", "exact match"),
    ];
    let refined = refine_hits(Some(client.turn()), "query", hits).await;
    let ids: Vec<&str> = refined.iter().map(|h| h.id.as_str()).collect();
    assert_eq!(ids, vec!["3", "2"]);

    let cards: Vec<LessonCard> = vec![
        (10, "noise".into(), Some("ignore".into())),
        (20, "med".into(), Some("use med".into())),
        (30, "top".into(), Some("use top".into())),
    ];
    let refined_cards = refine_cards(Some(client.turn()), "query", cards).await;
    let cids: Vec<i64> = refined_cards.iter().map(|(id, _, _)| *id).collect();
    assert_eq!(cids, vec![30, 20]);

    // Timeout fallback test: server sleeps longer than 120ms deadline -> untouched baseline returned!
    let slow_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let slow_addr = slow_listener.local_addr().unwrap();
    let slow_app = Router::new().route(
        "/v1/systemone",
        post(|| async {
            tokio::time::sleep(Duration::from_millis(400)).await;
            (StatusCode::OK, "{}")
        }),
    );
    tokio::spawn(async move {
        let _ = axum::serve(slow_listener, slow_app).await;
    });

    let slow = client_for(
        Url::parse(&format!("http://{slow_addr}/v1/systemone")).unwrap(),
        120,
        120,
    );
    let baseline = vec![hit("a", "first", "one"), hit("b", "second", "two")];
    let fallback = refine_hits(Some(slow.turn()), "query", baseline.clone()).await;
    assert_eq!(
        fallback.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(),
        vec!["a", "b"]
    );
    let mut profile = RecallProfile::default();
    apply_mode(&mut Some(slow.turn()), &mut profile, "query").await;
    assert_eq!(profile.judged, None);
    let giga_err = slow
        .classify_giga(&[source("s1", SourceRole::User, "rule")], &[])
        .await
        .err()
        .unwrap();
    assert_eq!(giga_err, TransportError::Timeout);
}
