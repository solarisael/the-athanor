use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use futures_util::{SinkExt, StreamExt};
use hearth_ids::{RoomKey, UuidLower};
use house_runtime::{Config, House, Mode};
use protocol::{
    Failure, FailureClass, PortableReply, PortableRequest, ServerBody, ServerEnvelope,
    ServerResponse, SubscriptionTopic,
};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::time::timeout;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

const TOKEN: &str = "private-credentials-never-in-the-response";
const ID: &str = "272872e6-7092-4364-b4fc-9fa933665191";

async fn vault(dir: &TempDir) -> Result<(Arc<House>, Router)> {
    let root = dir.path().join("notes");
    std::fs::create_dir_all(root.join("attic"))?;
    std::fs::create_dir_all(root.join("den"))?;
    let house = House::start(Config {
        state_dir: dir.path().join("state"),
        secret: [11; 32],
        mode: Mode::Vault {
            root,
            rooms: vec![RoomKey::parse("attic")?, RoomKey::parse("den")?],
        },
    })
    .await?;
    let router = host::router(house.clone(), TOKEN.into());

    Ok((house, router))
}

async fn http(app: &Router, request: Request<Body>, status: StatusCode) -> Result<String> {
    let response = app.clone().oneshot(request).await?;
    assert_eq!(response.status(), status);
    let bytes = to_bytes(response.into_body(), 16384).await?;
    let body = String::from_utf8(bytes.to_vec())?;
    assert!(!body.contains(TOKEN));

    Ok(body)
}

#[tokio::test]
async fn bearer_precedes_room_lookup_upgrade_and_body_parsing() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (house, app) = vault(&dir).await?;
    let auth = format!("Bearer {TOKEN}");
    let ws = "/room/attic/ws";

    for request in [
        Request::get("/room/unknown/spirits"),
        Request::post("/room/attic/session"),
        Request::post("/v1/proof/record"),
        Request::post("/v1/proof/query"),
        Request::post("/v1/proof/status"),
        Request::get("/room/attic/insula/status"),
        Request::get(ws),
        Request::get(ws).header(header::AUTHORIZATION, format!("Bearer {TOKEN}x")),
        Request::get(ws)
            .header(header::AUTHORIZATION, &auth)
            .header(header::AUTHORIZATION, &auth),
        Request::get(format!("{ws}?token={TOKEN}")).header(header::AUTHORIZATION, &auth),
        Request::get(ws)
            .header(header::AUTHORIZATION, &auth)
            .header(header::SEC_WEBSOCKET_PROTOCOL, TOKEN),
    ] {
        let body = http(&app, request.body(Body::empty())?, StatusCode::UNAUTHORIZED).await?;
        assert_eq!(
            serde_json::from_str::<Failure>(&body)?.class(),
            FailureClass::Unauthorized
        );
    }

    let get = |uri: &str| {
        Request::get(uri)
            .header(header::AUTHORIZATION, &auth)
            .body(Body::empty())
    };
    let body = http(&app, get("/room/unknown/spirits")?, StatusCode::NOT_FOUND).await?;
    assert_eq!(
        serde_json::from_str::<Failure>(&body)?.class(),
        FailureClass::NotFound
    );
    let body = http(&app, get("/room/attic/insula/status")?, StatusCode::OK).await?;
    assert_eq!(
        serde_json::from_str::<ServerResponse>(&body)?,
        ServerResponse::Insula { transitions: 0 }
    );

    house.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn proof_writes_are_bounded_and_fenced_by_house_shutdown() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (house, app) = vault(&dir).await?;
    let post = |path: &str, body: String| {
        Request::post(path)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
    };
    let target = serde_json::json!({"repo_key": "project", "git_tree_sha": "a".repeat(40)});
    let mut record = serde_json::json!({
        "repo_key": "project", "git_tree_sha": "a".repeat(40), "proof_kind": "tests",
        "command": "cargo test", "verdict": "pass", "artifact_paths": [],
        "base_commit_sha": "b".repeat(40), "base_tree_sha": "c".repeat(40),
    });
    let path = "/v1/proof/record";
    let oversized = format!("{record}{}", " ".repeat(2 * 1024 * 1024));
    http(&app, post(path, oversized)?, StatusCode::PAYLOAD_TOO_LARGE).await?;

    let body = http(&app, post(path, record.to_string())?, StatusCode::OK).await?;
    let receipt = serde_json::from_str::<proof_gate::Receipt>(&body)?;
    assert_eq!(receipt.record.verdict, proof_gate::Verdict::Pass);
    assert!(!receipt.red_to_green);

    house.shutdown().await;
    record["verdict"] = "fail".into();
    let body = http(
        &app,
        post(path, record.to_string())?,
        StatusCode::INTERNAL_SERVER_ERROR,
    )
    .await?;
    assert_eq!(
        serde_json::from_str::<Failure>(&body)?.class(),
        FailureClass::OutcomeUnknown
    );

    let (reopened, app) = vault(&dir).await?;
    let request = post("/v1/proof/status", target.to_string())?;
    let body = http(&app, request, StatusCode::OK).await?;
    assert_eq!(
        serde_json::from_str::<Vec<proof_gate::Receipt>>(&body)?,
        [receipt]
    );
    reopened.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn invalid_or_oversize_attach_cannot_claim_the_recipient_or_cross_rooms() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (house, app) = vault(&dir).await?;
    let session = |room: &str, body: String| {
        Request::post(format!("/room/{room}/session"))
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
    };
    let instance_id = UuidLower::parse(ID)?;
    let attach = serde_json::to_string(&PortableRequest::Attach {
        instance_id,
        chat_recipient: true,
    })?;
    let oversize = format!("{attach}{}", " ".repeat(2 * 1024 * 1024));
    let forged = attach.replacen('{', "{\"room\":\"den\",", 1);

    for (input, status) in [
        (oversize, StatusCode::PAYLOAD_TOO_LARGE),
        (forged, StatusCode::BAD_REQUEST),
    ] {
        let body = http(&app, session("attic", input)?, status).await?;
        assert_eq!(
            serde_json::from_str::<Failure>(&body)?.class(),
            FailureClass::InvalidInput
        );
    }

    let status = |room: &str| session(room, r#"{"action":"status"}"#.into());
    let vacant = PortableReply::Status {
        instances: vec![],
        chat_recipient: None,
    };
    let body = http(&app, status("attic")?, StatusCode::OK).await?;
    assert_eq!(serde_json::from_str::<PortableReply>(&body)?, vacant);
    http(&app, session("attic", attach)?, StatusCode::OK).await?;
    let body = http(&app, status("attic")?, StatusCode::OK).await?;
    assert_eq!(
        serde_json::from_str::<PortableReply>(&body)?,
        PortableReply::Status {
            instances: vec![instance_id],
            chat_recipient: Some(instance_id),
        }
    );
    let body = http(&app, status("den")?, StatusCode::OK).await?;
    assert_eq!(serde_json::from_str::<PortableReply>(&body)?, vacant);

    house.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn upgraded_socket_refuses_forged_subscription_and_drains_on_shutdown() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (house, app) = vault(&dir).await?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("ws://{}/room/attic/ws", listener.local_addr()?);
    let stop = CancellationToken::new();
    let server = axum::serve(listener, app).with_graceful_shutdown(stop.clone().cancelled_owned());
    let task = tokio::spawn(server.into_future());
    let mut request = url.into_client_request()?;
    request
        .headers_mut()
        .insert(header::AUTHORIZATION, format!("Bearer {TOKEN}").parse()?);

    let (mut socket, _) = connect_async(request).await?;
    let subscribe = |room: &str| {
        Message::text(format!(
            r#"{{"meta":{{"request_id":"{ID}","room":"{room}"}},"command":{{"type":"subscribe","topic":"chat"}}}}"#
        ))
    };
    let bound = Duration::from_secs(3);

    for (input, class) in [
        (
            Message::binary(TOKEN.as_bytes()),
            FailureClass::InvalidInput,
        ),
        (
            Message::text(format!("{{\"{TOKEN}\":true}}")),
            FailureClass::InvalidInput,
        ),
        (subscribe("den"), FailureClass::Forbidden),
    ] {
        socket.send(input).await?;
        let reply = timeout(bound, socket.next())
            .await?
            .context("missing refusal")??;
        let text = reply.to_text()?;
        assert!(!text.contains(TOKEN));
        let envelope: ServerEnvelope = serde_json::from_str(text)?;
        assert!(matches!(envelope.body, ServerBody::Error(error) if error.class() == class));
    }

    socket.send(subscribe("attic")).await?;
    let reply = timeout(bound, socket.next())
        .await?
        .context("missing subscription")??;
    let envelope: ServerEnvelope = serde_json::from_str(reply.to_text()?)?;
    assert_eq!(envelope.request_id, Some(UuidLower::parse(ID)?));
    assert!(matches!(
        envelope.body,
        ServerBody::Response(ServerResponse::Subscribed {
            topic: SubscriptionTopic::Chat,
            ..
        })
    ));

    let room = house
        .room(&RoomKey::parse("attic")?)
        .await
        .context("active attic")?;
    assert!(!room.tasks.is_empty());
    timeout(bound, house.shutdown()).await?;
    assert!(room.tasks.is_empty());
    let closed = timeout(bound, socket.next())
        .await?
        .context("missing shutdown frame")??;
    assert!(closed.is_close());
    stop.cancel();
    timeout(bound, task).await???;

    Ok(())
}
