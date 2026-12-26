//! A plain-HTTP loopback endpoint must not hand the key to a configured proxy.
use std::{net::TcpListener, process::Command, time::Duration};

use hearth_ids::NonEmptyText;
use jev_client::{JevClient, apply_mode};
use presence::RecallProfile;

/// Runs only as the child below: proxy variables are read once per process.
#[tokio::test]
#[ignore = "child process of the_key_never_reaches_a_proxy"]
async fn child() {
    let client = JevClient::new(
        "http://127.0.0.1:9/v1/systemone".parse().unwrap(),
        "sk-secret".into(),
        NonEmptyText::parse("jev-latest").unwrap(),
        Duration::from_millis(500),
        Duration::from_millis(500),
    )
    .unwrap();
    let mut profile = RecallProfile::default();
    apply_mode(&mut Some(client.turn()), &mut profile, "where is the lamp").await;
    assert_eq!(profile.judged, None);
}

#[test]
fn the_key_never_reaches_a_proxy() {
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    proxy.set_nonblocking(true).unwrap();
    let url = format!("http://{}", proxy.local_addr().unwrap());
    let mut child = Command::new(std::env::current_exe().unwrap());
    for name in ["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
        child.env(name, &url);
    }
    child.env_remove("NO_PROXY").env_remove("no_proxy");
    let status = child
        .args(["--exact", "child", "--ignored"])
        .status()
        .unwrap();
    assert!(status.success());
    let refused = proxy.accept().map(drop).unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::WouldBlock);
}
