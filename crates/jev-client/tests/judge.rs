use std::sync::{
    Arc,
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
use jev_client::{GigaJudge, JevClient, apply_mode, refine_cards, refine_hits};
use presence::{LessonCard, Mode, RecallProfile};
use protocol::RecallHit;
use serde_json::{Map, Value, json};
use tokio::net::TcpListener;
use url::Url;

type Handler = Arc<dyn Fn(HeaderMap, Value) -> (StatusCode, Vec<(String, String)>, String) + Send + Sync>;

async fn spawn_mock(handler: Handler) -> (Url, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_clone = calls.clone();
    let app = Router::new()
        .route(
            "/v1/systemone",
            post(
                |State((h, c)): State<(Handler, Arc<AtomicUsize>)>, headers: HeaderMap, body: String| async move {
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
        source("src-1", SourceRole::User, "Never bypass SQL pre-retrieval fences."),
        source("src-a", SourceRole::Assistant, "Assistant line must be skipped."),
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
async fn giga_maps_http_redirect_oversize_and_uncalibrated_answers_cleanly() {
    // 1. Redirect is never followed -> Rejected (302)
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
        .err().unwrap();
    assert_eq!(err, ClassifierFailure::Rejected);

    // 2. 503 -> Temporary
    let (url, _) = spawn_mock(Arc::new(|_, _| (StatusCode::SERVICE_UNAVAILABLE, vec![], String::new()))).await;
    let err = client_for(url, 500, 1000)
        .classify_giga(&[source("s1", SourceRole::User, "keep this")], &[])
        .await
        .err().unwrap();
    assert_eq!(err, ClassifierFailure::Temporary);

    // 3. Oversize >64 KiB bomb -> InvalidEvidence
    let (url, _) = spawn_mock(Arc::new(|_, _| (StatusCode::OK, vec![], "x".repeat(70_000)))).await;
    let err = client_for(url, 500, 1000)
        .classify_giga(&[source("s1", SourceRole::User, "keep this")], &[])
        .await
        .err().unwrap();
    assert_eq!(err, ClassifierFailure::InvalidEvidence);

    // 4. Non-argmax choice -> InvalidEvidence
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
        .err().unwrap();
    assert_eq!(err, ClassifierFailure::InvalidEvidence);
}

#[tokio::test]
async fn giga_handles_heavy_four_byte_utf8_within_packet_cap() {
    let (url, _) = spawn_mock(Arc::new(|_, body| {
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

    let heavy = "🔥".repeat(2000);
    let sources: Vec<Source> = (0..8)
        .map(|i| source(&format!("u-{i}"), SourceRole::User, &format!("{i}:{heavy}")))
        .collect();
    let drafts = client_for(url, 1500, 3000)
        .classify_giga(&sources, &[])
        .await
        .unwrap();
    assert_eq!(drafts.len(), 8);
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
    apply_mode(Some(&client), &mut explicit, "debug the router").await;
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(explicit.judged, None);

    // Auto mode gets judged.
    let mut auto = RecallProfile::default();
    apply_mode(Some(&client), &mut auto, "something feels weird in host").await;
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
    let refined = refine_hits(Some(&client), "query", hits).await;
    let ids: Vec<&str> = refined.iter().map(|h| h.id.as_str()).collect();
    assert_eq!(ids, vec!["3", "2"]);

    let cards: Vec<LessonCard> = vec![
        (10, "noise".into(), Some("ignore".into())),
        (20, "med".into(), Some("use med".into())),
        (30, "top".into(), Some("use top".into())),
    ];
    let refined_cards = refine_cards(Some(&client), "query", cards).await;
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
    let fallback = refine_hits(Some(&slow), "query", baseline.clone()).await;
    assert_eq!(
        fallback.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(),
        vec!["a", "b"]
    );
    let mut profile = RecallProfile::default();
    apply_mode(Some(&slow), &mut profile, "query").await;
    assert_eq!(profile.judged, None);
    let giga_err = slow
        .classify_giga(&[source("s1", SourceRole::User, "rule")], &[])
        .await
        .err().unwrap();
    assert_eq!(giga_err, ClassifierFailure::Timeout);
}
