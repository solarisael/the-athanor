//! A plain-HTTP loopback endpoint must not hand the key to a configured proxy.
use std::{net::TcpListener, process::Command, time::Duration};

use axum::{Json, Router, http::HeaderMap, routing::post};
use hearth_ids::NonEmptyText;
use jev_client::{JevClient, apply_mode};
use presence::{Mode, RecallProfile};
use serde_json::{Value, json};
use tokio::{sync::mpsc, time};

/// Runs only as the child below: proxy variables are read once per process.
#[tokio::test]
#[ignore = "child process of the_key_never_reaches_a_proxy"]
async fn child() {
    let client = JevClient::new(
        std::env::var("TEST_JEV_ENDPOINT").unwrap().parse().unwrap(),
        "sk-secret".into(),
        NonEmptyText::parse("jev-latest").unwrap(),
        Duration::from_secs(2),
        Duration::from_secs(2),
    )
    .unwrap();
    let mut profile = RecallProfile::default();
    apply_mode(&mut Some(client.turn()), &mut profile, "where is the lamp").await;
    assert_eq!(profile.judged, Some(Mode::Work));
}

#[tokio::test]
async fn the_key_never_reaches_a_proxy() {
    let direct = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1/systemone", direct.local_addr().unwrap());
    let (send, mut received) = mpsc::unbounded_channel();
    let app = Router::new().route(
        "/v1/systemone",
        post(move |headers: HeaderMap, Json(body): Json<Value>| async move {
            send.send((headers, body)).unwrap();
            Json(json!({
                "model": "jev-latest",
                "answers": { "mode": {
                    "type": "choice", "choice": "work", "confidence": 0.9,
                    "probabilities": { "conversation": 0.05, "work": 0.9, "mixed": 0.03, "quiet": 0.02 }
                }}
            }))
        }),
    );
    let server = tokio::spawn(axum::serve(direct, app).into_future());
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    proxy.set_nonblocking(true).unwrap();
    let url = format!("http://{}", proxy.local_addr().unwrap());
    let mut child = Command::new(std::env::current_exe().unwrap());
    for name in ["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
        child.env(name, &url);
    }
    let mut child = child
        .env_remove("NO_PROXY")
        .env_remove("no_proxy")
        .env("TEST_JEV_ENDPOINT", endpoint)
        .args(["--exact", "child", "--ignored"])
        .spawn()
        .unwrap();
    let status = time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                return status;
            }
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        child.kill().unwrap();
        child.wait().unwrap();
        panic!("Jev child did not finish");
    });
    server.abort();
    let refused = proxy.accept().map(drop).unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::WouldBlock);
    assert!(status.success());
    let (headers, body) = received.try_recv().expect("missing direct Jev POST");
    assert_eq!(headers["authorization"], "Bearer sk-secret");
    assert_eq!(body["state"]["query"], "where is the lamp");
    assert_eq!(body["questions"]["mode"]["type"], "choice");
    assert!(received.is_empty());
}
