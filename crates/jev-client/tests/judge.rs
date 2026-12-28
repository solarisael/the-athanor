use std::time::Duration;

use axum::{
    Router,
    body::Bytes,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::post,
};
use giga::{CandidateDraft, Classifier, ClassifierFailure, Source, SourceRole};
use hearth_ids::{NonEmptyText, Sha256Hex};
use jev_client::{GigaJudge, JevClient, TransportError, apply_mode, refine_cards, refine_hits};
use presence::{LessonCard, Mode, RecallProfile, recall::Intent};
use protocol::RecallHit;
use serde_json::{Map, Value, json};
use tokio::{
    net::{TcpListener, TcpSocket},
    sync::mpsc,
};
use url::Url;

struct Requests(mpsc::UnboundedReceiver<(HeaderMap, usize, Value)>);

impl Requests {
    // Check the wire contract in the test task, including requests that time out.
    fn take(&mut self, schema: &str) -> Value {
        let (headers, bytes, mut body) = self.0.try_recv().expect("missing Jev POST");
        assert_eq!(headers["authorization"], "Bearer sk-test-token-9999");
        assert_eq!(body["model"], "jev-latest");
        let state = body["state"].take();
        assert_eq!(state["schemaVersion"], schema);
        let questions = body["questions"].as_object_mut().unwrap();
        match schema {
            "jev-mode.v1" => {
                assert_eq!(questions.remove("mode").unwrap()["type"], "choice");
            }
            "jev-recall.v2" => {
                for card in state["cards"].as_array().unwrap() {
                    let token = card["token"].as_str().unwrap();
                    assert!(!token.is_empty());
                    assert_eq!(questions.remove(token).unwrap()["type"], "noul");
                }
            }
            "jev-giga.v1" => {
                assert!(bytes <= 32_768, "{bytes} bytes");
                for (i, row) in state["sources"].as_array().unwrap().iter().enumerate() {
                    assert!(!row["id"].as_str().unwrap().is_empty());
                    for (key, kind) in [
                        ("kind", "choice"),
                        ("priority", "score"),
                        ("durability", "score"),
                    ] {
                        let id = format!("{key}_{i}");
                        assert_eq!(questions.remove(&id).unwrap()["type"], kind, "{id}");
                    }
                }
            }
            _ => unreachable!(),
        }
        assert!(questions.is_empty(), "unmatched questions: {questions:?}");
        state
    }

    fn cards(&mut self, query: &str) -> Value {
        let mut state = self.take("jev-recall.v2");
        assert_eq!(state["query"], query);
        state["cards"].take()
    }

    fn done(&self) {
        assert!(self.0.is_empty(), "unexpected Jev request");
    }
}

async fn spawn_mock<R: IntoResponse + 'static>(
    delay_ms: u64,
    reply: impl Fn(&Value) -> R + Clone + Send + Sync + 'static,
) -> (Url, Requests) {
    let (send, received) = mpsc::unbounded_channel();
    let app = Router::new().route(
        "/v1/systemone",
        post(move |headers: HeaderMap, raw: Bytes| async move {
            let body = serde_json::from_slice(&raw).unwrap();
            let response = reply(&body).into_response();
            let _ = send.send((headers, raw.len(), body));
            if delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            }
            response
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/systemone", listener.local_addr().unwrap());
    tokio::spawn(axum::serve(listener, app).into_future());
    (Url::parse(&url).unwrap(), Requests(received))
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

fn giga_reply(ratings: &[(&str, f64, f64)]) -> String {
    let mut answers = Map::new();
    for (i, &(kind, priority, durability)) in ratings.iter().enumerate() {
        answers.insert(format!("kind_{i}"), kind_choice(kind));
        answers.insert(format!("priority_{i}"), score_ans(priority));
        answers.insert(format!("durability_{i}"), score_ans(durability));
    }
    json!({ "model": "jev-latest", "answers": answers }).to_string()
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
    let (url, mut requests) = spawn_mock(0, |_| {
        let reply = giga_reply(&[
            ("none", 0.9, 0.9),
            ("memory", 0.2, 0.9),
            ("coding_lesson", 0.85, 0.9),
            ("memory", 0.9, 0.1),
        ]);
        format!("\u{feff}{reply}")
    })
    .await;
    let client = client_for(url, 1500, 3000);
    let sources = [
        source("src-1", SourceRole::User, "Just chatting."),
        source(
            "src-a",
            SourceRole::Assistant,
            "Assistant line must be skipped.",
        ),
        source("src-2", SourceRole::User, "A minor preference."),
        source(
            "src-3",
            SourceRole::User,
            "Never bypass SQL pre-retrieval fences.",
        ),
        source("src-4", SourceRole::User, "For this turn only."),
    ];
    let known = [NonEmptyText::parse("Postgres is in use.").unwrap()];
    let judge = GigaJudge::new(Some(&client), &StubFallback);
    let drafts = judge.classify(&sources, &known).await.unwrap();
    let state = requests.take("jev-giga.v1");
    requests.done();
    let texts: Vec<_> = state["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["text"].as_str().unwrap())
        .collect();
    assert_eq!(texts, [0, 2, 3, 4].map(|i| sources[i].text.as_str()));
    assert_eq!(state["known_memory"], json!([known[0].as_str()]));
    assert_eq!(drafts.len(), 1);
    assert_eq!(
        drafts[0].summary.as_str(),
        "[coding_lesson] Never bypass SQL pre-retrieval fences."
    );
    assert_eq!(drafts[0].proof_ids, [sources[3].id.clone()]);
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
    let (url, _) = spawn_mock(0, |_| (StatusCode::FOUND, [("location", "/steal")], "")).await;
    let err = client_for(url, 500, 1000)
        .classify_giga(&[source("s1", SourceRole::User, "keep this")], &[])
        .await
        .err()
        .unwrap();
    assert_eq!(err, TransportError::HttpStatus(302));

    // 2. Unavailable.
    let (url, _) = spawn_mock(0, |_| StatusCode::SERVICE_UNAVAILABLE).await;
    let err = client_for(url, 500, 1000)
        .classify_giga(&[source("s1", SourceRole::User, "keep this")], &[])
        .await
        .err()
        .unwrap();
    assert_eq!(err, TransportError::HttpStatus(503));

    // 3. A response over 64 KiB.
    let (url, _) = spawn_mock(0, |_| "x".repeat(70_000)).await;
    let err = client_for(url, 500, 1000)
        .classify_giga(&[source("s1", SourceRole::User, "keep this")], &[])
        .await
        .err()
        .unwrap();
    assert_eq!(err, TransportError::Oversize);

    // 4. A choice that is not the most probable one.
    let (url, _) = spawn_mock(0, |_| {
        let mut choice = kind_choice("none");
        choice["choice"] = json!("memory");
        json!({
            "model": "jev-latest",
            "answers": {
                "kind_0": choice,
                "priority_0": score_ans(0.9),
                "durability_0": score_ans(0.9),
            }
        })
        .to_string()
    })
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
    let (url, mut requests) = spawn_mock(0, |_| giga_reply(&[("memory", 0.8, 0.8); 8])).await;
    let client = client_for(url, 1500, 3000);
    let known: Vec<_> = (0..8)
        .map(|i| NonEmptyText::parse(format!("{i}{}", "🔥".repeat(1023))).unwrap())
        .collect();
    for unit in ["🔥", "\"", "\\", "\n!", "漢", "\u{1b}[31mred"] {
        let heavy = unit.repeat(2000);
        let sources: Vec<Source> = (0..8)
            .map(|i| {
                let id = format!("{i}{}", "🔥".repeat(255));
                source(&id, SourceRole::User, &format!("{i}:{heavy}"))
            })
            .collect();
        let drafts = client.classify_giga(&sources, &known).await.unwrap();
        assert_eq!(drafts.len(), 8, "{unit:?}");
        let state = requests.take("jev-giga.v1");
        assert_eq!(state["sources"].as_array().unwrap().len(), 8);
        assert_eq!(state["known_memory"].as_array().unwrap().len(), 8);
        let printable = unit.replace('\u{1b}', "");
        for (i, draft) in drafts.iter().enumerate() {
            let text = state["sources"][i]["text"].as_str().unwrap();
            assert!(text.starts_with(&format!("{i}:{printable}")));
            assert!(!text.contains('\u{1b}'));
            let memory = state["known_memory"][i].as_str().unwrap();
            assert!(memory.starts_with(&format!("{i}🔥")));
            assert_eq!(draft.proof_ids, [sources[i].id.clone()]);
        }
    }
    requests.done();
}

#[tokio::test]
async fn every_provider_failure_falls_back_to_the_local_classifier() {
    let sources = [source("s1", SourceRole::User, "keep this")];
    for status in [302, 307, 400, 401, 403, 404, 408, 429, 500, 503, 200] {
        let (url, mut requests) = spawn_mock(0, move |_| {
            (
                StatusCode::from_u16(status).unwrap(),
                "<html>captive portal</html>",
            )
        })
        .await;
        let client = client_for(url, 500, 1000);
        let judge = GigaJudge::new(Some(&client), &StubFallback);
        let drafts = judge.classify(&sources, &[]).await.unwrap();
        assert_eq!(drafts[0].summary.as_str(), "fallback-used", "{status}");
        assert_eq!(
            requests.take("jev-giga.v1")["sources"][0]["text"],
            sources[0].text
        );
        requests.done();
    }

    // Reserve the port without listening so another process cannot take it.
    let socket = TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let url = format!("http://{}/v1/systemone", socket.local_addr().unwrap());
    let refused = client_for(url.parse().unwrap(), 500, 1000);
    assert_eq!(
        refused.classify_giga(&sources, &[]).await.err(),
        Some(TransportError::Network)
    );
    let judge = GigaJudge::new(Some(&refused), &StubFallback);
    let drafts = judge.classify(&sources, &[]).await.unwrap();
    assert_eq!(drafts[0].summary.as_str(), "fallback-used");
}

async fn turn_mock(scores: &'static [f64], delay_ms: u64) -> (Url, Requests) {
    spawn_mock(delay_ms, move |body| {
        if body["state"]["sources"].is_array() {
            return giga_reply(&[("memory", 0.9, 0.9)]);
        }
        let mut answers = Map::new();
        if let Some(cards) = body["state"]["cards"].as_array() {
            for (card, score) in cards.iter().zip(scores) {
                let token = card["token"].as_str().unwrap().to_owned();
                answers.insert(token, json!({ "type": "noul", "noul": score }));
            }
        } else {
            answers.insert("mode".into(), json!({
                "type": "choice", "choice": "work", "confidence": 0.88,
                "probabilities": { "conversation": 0.05, "work": 0.88, "mixed": 0.05, "quiet": 0.02 }
            }));
        }
        json!({ "model": "jev-latest", "answers": answers }).to_string()
    }).await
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

    let (url, mut requests) = turn_mock(&[0.49; 3], 0).await;
    let client = client_for(url, 1000, 1000);
    let kept = refine_hits(Some(client.turn()), "something else", hits()).await;
    assert_eq!(ids(&kept), ["7", "8", "canon:3"]);
    assert_eq!(
        requests.cards("something else").as_array().unwrap().len(),
        3
    );
    let cards: Vec<LessonCard> = vec![(1, "one".into(), None), (2, "two".into(), None)];
    assert_eq!(
        refine_cards(Some(client.turn()), "query", cards.clone()).await,
        cards
    );
    let sent = requests.cards("query");
    assert_eq!(sent[0]["text"], "one");
    assert_eq!(sent[1]["text"], "two");
    requests.done();

    // Only Tide table earns a high score.
    let (url, mut requests) = turn_mock(&[0.9, 0.1, 0.1], 0).await;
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
        let cards = requests.cards(query);
        for (i, hit) in hits().iter().enumerate() {
            assert_eq!(cards[i]["label"], hit.title);
            assert_eq!(cards[i]["text"], hit.excerpt);
        }
    }
    requests.done();
}

#[tokio::test]
async fn jev_judges_corrections_before_the_original_text() {
    let (url, mut requests) = turn_mock(&[0.9], 0).await;
    let client = client_for(url, 1000, 1000);
    let mut gate = hit("1", "Harbor gate", "The gate closes at six.");
    gate.amendments = vec![
        "It closes at eight.".into(),
        "It closes at \u{1b}[1mnine.".into(),
    ];
    refine_hits(Some(client.turn()), "when does it close", vec![gate]).await;
    let cards = requests.cards("when does it close");
    let text = cards[0]["text"].as_str().unwrap();
    assert!(!text.contains('\u{1b}'));
    let latest = text.find("nine.").unwrap();
    let older = text.find("It closes at eight.").unwrap();
    let original = text.find("The gate closes at six.").unwrap();
    assert!(latest < older && older < original, "{text}");
}

#[tokio::test]
async fn mode_is_judged_only_when_the_answer_matters() {
    let (url, mut requests) = turn_mock(&[], 0).await;
    let client = client_for(url, 1000, 1000);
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
        (fixed(Mode::Mixed), "where is the lamp"),
    ] {
        apply_mode(&mut Some(client.turn()), &mut profile, query).await;
        assert_eq!(profile.judged, None, "{query}");
    }
    requests.done();

    let mut profile = RecallProfile {
        active_project: true,
        ..auto()
    };
    apply_mode(&mut Some(client.turn()), &mut profile, "where is the lamp").await;
    assert_eq!(profile.judged, Some(Mode::Work));
    let state = requests.take("jev-mode.v1");
    assert_eq!(state["query"], "where is the lamp");
    assert_eq!(state["active_project"], true);
    requests.done();
}

#[tokio::test]
async fn mode_and_rerank_share_one_turn_budget() {
    // Either response fits a fresh turn; both together exceed it.
    let (url, mut requests) = turn_mock(&[0.1, 0.9], 375).await;
    let client = client_for(url.clone(), 600, 1000);
    let query = "where is the lamp";
    let hits = vec![hit("1", "noise", "rain"), hit("2", "signal", "by the desk")];
    let fresh = refine_hits(Some(client.turn()), query, hits.clone()).await;
    assert_eq!(fresh, &hits[1..]);
    let sent = requests.cards(query);
    assert_eq!(sent[0]["text"], "rain");
    assert_eq!(sent[1]["text"], "by the desk");

    let mut judge = Some(client.turn());
    let mut profile = RecallProfile::default();
    apply_mode(&mut judge, &mut profile, query).await;
    assert_eq!(profile.judged, Some(Mode::Work));
    assert_eq!(requests.take("jev-mode.v1")["query"], query);
    let kept = refine_hits(judge, query, hits.clone()).await;
    assert_eq!(kept, hits);
    let sent = requests.cards(query);
    assert_eq!(sent[0]["text"], "rain");
    assert_eq!(sent[1]["text"], "by the desk");
    requests.done();

    // An expired turn cannot even start another POST.
    let impatient = client_for(url, 150, 1000);
    let mut judge = Some(impatient.turn());
    let mut profile = RecallProfile::default();
    apply_mode(&mut judge, &mut profile, query).await;
    assert_eq!(profile.judged, None);
    assert_eq!(requests.take("jev-mode.v1")["query"], query);
    assert_eq!(refine_hits(judge, query, hits.clone()).await, hits);
    requests.done();
}

#[tokio::test]
async fn refine_hits_and_cards_reorder_and_fallback_cleanly_on_timeout() {
    let hits = vec![
        hit("1", "noise", "irrelevant"),
        hit("2", "medium", "useful"),
        hit("3", "best", "exact match"),
    ];
    let cards: Vec<LessonCard> = vec![
        (10, "noise".into(), Some("ignore".into())),
        (20, "med".into(), Some("use med".into())),
        (30, "top".into(), Some("use top".into())),
    ];
    let (url, mut requests) = turn_mock(&[0.2, 0.6, 0.95], 0).await;
    let client = client_for(url, 1000, 2000);
    let refined = refine_hits(Some(client.turn()), "query", hits.clone()).await;
    assert_eq!(
        refined
            .iter()
            .map(|hit| hit.id.as_str())
            .collect::<Vec<_>>(),
        ["3", "2"]
    );
    let sent = requests.cards("query");
    assert_eq!(sent[2]["text"], "exact match");
    let refined_cards = refine_cards(Some(client.turn()), "query", cards.clone()).await;
    assert_eq!(
        refined_cards.iter().map(|card| card.0).collect::<Vec<_>>(),
        [30, 20]
    );
    let sent = requests.cards("query");
    for (i, (_, title, rule)) in cards.iter().enumerate() {
        assert_eq!(sent[i]["label"], *title);
        assert_eq!(sent[i]["text"], rule.as_deref().unwrap());
    }
    requests.done();

    // Late valid answers would reorder both baselines if the timeout were ignored.
    let (url, mut requests) = turn_mock(&[0.2, 0.6, 0.95], 600).await;
    let slow = client_for(url, 200, 200);
    assert_eq!(
        refine_hits(Some(slow.turn()), "query", hits.clone()).await,
        hits
    );
    assert_eq!(requests.cards("query")[2]["text"], "exact match");
    assert_eq!(
        refine_cards(Some(slow.turn()), "query", cards.clone()).await,
        cards
    );
    assert_eq!(requests.cards("query")[2]["text"], "use top");
    let giga_err = slow
        .classify_giga(&[source("s1", SourceRole::User, "rule")], &[])
        .await
        .err()
        .unwrap();
    assert_eq!(giga_err, TransportError::Timeout);
    assert_eq!(requests.take("jev-giga.v1")["sources"][0]["text"], "rule");
    requests.done();
}
