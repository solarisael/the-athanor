//! The desktop door shares the room ring and the panel's admission boundary.

#[path = "surface/continuity.rs"]
mod continuity;

use super::{AppState, now_rfc3339, publish_chat, write_chat};
use crate::chat::CHAT_MAX_TEXT_CHARS;
use axum::extract::{State, rejection::JsonRejection};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

pub(crate) const CHAT_SNAPSHOT_PATH: &str = "/athanor/v1/chat/snapshot";
pub(crate) const CHAT_SAY_PATH: &str = "/athanor/v1/chat/say";
pub(crate) const ROOM_STATE_PATH: &str = "/athanor/v1/room/state";
pub(crate) const CONTINUITY_STATUS_PATH: &str = "/athanor/v1/continuity/status";
pub(crate) const CONTINUITY_WRITE_PATH: &str = "/athanor/v1/continuity/write";
const MAX_SAY_ID_CHARS: usize = 256;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyRequest {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SayRequest {
    text: String,
    say_id: String,
}

pub(super) fn router(state: AppState) -> Router {
    state.panel.protect(
        Router::new()
            .route(CHAT_SNAPSHOT_PATH, post(snapshot))
            .route(CHAT_SAY_PATH, post(say))
            .route(ROOM_STATE_PATH, post(room_state))
            .route(CONTINUITY_STATUS_PATH, post(continuity::status))
            .route(CONTINUITY_WRITE_PATH, post(continuity::write))
            .with_state(state.clone()),
    )
}

fn error(status: StatusCode, reason: impl ToString) -> Response {
    (status, Json(json!({ "error": reason.to_string() }))).into_response()
}

fn payload<T>(value: Result<Json<T>, JsonRejection>) -> Result<T, Response> {
    value
        .map(|Json(value)| value)
        .map_err(|reason| error(StatusCode::BAD_REQUEST, reason.body_text()))
}

async fn snapshot(
    State(state): State<AppState>,
    body: Result<Json<EmptyRequest>, JsonRejection>,
) -> Response {
    if let Err(response) = payload(body) {
        return response;
    }
    let chat = state.chat.lock().await;
    Json(json!({ "room": state.config.room, "messages": chat.snapshot(), "drafts": chat.drafts() })).into_response()
}

async fn say(
    State(state): State<AppState>,
    body: Result<Json<SayRequest>, JsonRejection>,
) -> Response {
    let request = match payload(body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    if request.text.trim().is_empty() || request.text.chars().count() > CHAT_MAX_TEXT_CHARS {
        return error(
            StatusCode::BAD_REQUEST,
            "text must contain 1 to 32768 characters",
        );
    }
    if request.say_id.trim().is_empty() || request.say_id.chars().count() > MAX_SAY_ID_CHARS {
        return error(
            StatusCode::BAD_REQUEST,
            "sayId must contain 1 to 256 characters",
        );
    }
    let identity = match state.room_store.identity(&state.config.spirit) {
        Ok(identity) => identity,
        Err(reason) => return error(StatusCode::SERVICE_UNAVAILABLE, reason),
    };
    let message = write_chat(&state, move |state, chat, sequence| {
        let message = chat.say(
            &identity.operator,
            &request.text,
            &request.say_id,
            now_rfc3339(),
        )?;

        if let Some(message) = &message {
            publish_chat(state, None, message.clone(), sequence);
        }

        Ok(message)
    })
    .await;
    let message = match message {
        Ok(message) => message,
        Err(reason) => return error(StatusCode::SERVICE_UNAVAILABLE, reason),
    };
    Json(json!({ "room": state.config.room, "accepted": true, "repeated": message.is_none(), "message": message })).into_response()
}

async fn room_state(
    State(state): State<AppState>,
    body: Result<Json<EmptyRequest>, JsonRejection>,
) -> Response {
    if let Err(response) = payload(body) {
        return response;
    }
    let started_at = state.runtime.lock().await.mirrored_policy_version();
    let mut root = match state.room_store.read_root() {
        Ok(root)
            if root.get("room").and_then(Value::as_str) == Some(state.config.room.as_str()) =>
        {
            root
        }
        Ok(_) => {
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                "room state names a foreign room",
            );
        }
        Err(reason) => return error(StatusCode::SERVICE_UNAVAILABLE, reason),
    };
    let runtime = state.runtime.lock().await;
    runtime.overlay_room_policy(&mut root, started_at);
    let presences: Vec<_> = runtime.presence.frames()
        .filter(|frame| frame.binding.room == state.config.room)
        .map(|frame| json!({ "session": frame.binding.session, "spirit": frame.binding.spirit, "operator": frame.binding.operator }))
        .collect();
    drop(runtime);
    let chat = state.chat.lock().await;
    let (entries, last_at) = chat.summary();
    let mut result = project_room(&state.config.room, &root);
    result["presences"] = json!(presences);
    result["chat"] = json!({ "entries": entries, "lastAt": last_at });
    Json(result).into_response()
}

fn project_room(room: &str, root: &Value) -> Value {
    let mut result = json!({
        "room": room,
        "operator": root.get("operator").and_then(Value::as_str),
        "spirit": root.get("embodiedSpirit").and_then(Value::as_str).or_else(|| root.get("agentName").and_then(Value::as_str)),
    });
    if let Some(enabled) = root
        .pointer("/routingMode/enabled")
        .and_then(Value::as_bool)
    {
        result["routingMode"] = json!(if enabled { "on" } else { "off" });
    }
    if let Some(policy) = root.get("recallPolicy").filter(|value| value.is_object()) {
        result["recallPolicy"] = policy.clone();
    }
    if let Some(model) = root
        .pointer("/modelDefault/model")
        .filter(|value| value.is_string() || value.is_null())
    {
        result["modelDefault"] = model.clone();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::super::Host;
    use super::*;
    use crate::config::{HostConfig, KnockAutonomy};
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use futures_util::{SinkExt, StreamExt};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::{broadcast::error::TryRecvError, oneshot};
    use tokio_tungstenite::{
        MaybeTlsStream, WebSocketStream, connect_async,
        tungstenite::{Message, client::IntoClientRequest},
    };
    use tokio_util::task::AbortOnDropHandle;
    use tokio_util::{sync::CancellationToken, task::TaskTracker};
    use tower::ServiceExt;

    type ChatSocket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

    struct Fixture {
        host: Host,
        directory: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let directory =
                std::env::temp_dir().join(format!("athanor-surface-{}", uuid::Uuid::new_v4()));
            let config = HostConfig {
                bind: "127.0.0.1:0".parse().unwrap(),
                bearer_token: "surface-test".into(),
                room_dir: directory.clone(),
                state_dir: directory.join("host"),
                house_dir: None,
                house_id: "solarisael".into(),
                room: "kodo".into(),
                spirit: "Kodo".into(),
                session: "surface-session".into(),
                database_url: None,
                nats_url: None,
                nats_auth: None,
                knock_autonomy: KnockAutonomy::Off,
                operator: None,
            };
            std::fs::create_dir_all(config.room_state_path().parent().unwrap()).unwrap();
            let root = json!({
                "room": "kodo", "operator": "Sol", "embodiedSpirit": "Kodo",
                "recallPolicy": {
                    "requestedMode": "auto", "resolvedMode": "conversation",
                    "workingSetEntries": 0, "recoveryPending": false, "recoveryTerms": [],
                    "activeProject": null, "resolutionReason": "test",
                    "lastRefreshReason": null, "lastRefreshAt": null,
                    "degraded": null, "updatedAt": null
                }
            });
            std::fs::write(config.room_state_path(), root.to_string()).unwrap();
            let host =
                Host::new(config, None, CancellationToken::new(), TaskTracker::new()).unwrap();
            Self { host, directory }
        }

        async fn post(&self, path: &str, body: Value, authenticated: bool) -> (StatusCode, Value) {
            let mut request = Request::builder()
                .method("POST")
                .uri(path)
                .header("content-type", "application/json");
            if authenticated {
                request = request.header("authorization", "Bearer surface-test");
            }
            let response = self
                .host
                .router()
                .oneshot(request.body(Body::from(body.to_string())).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
            (status, serde_json::from_slice(&bytes).unwrap())
        }

        async fn socket(&self) -> (ChatSocket, AbortOnDropHandle<()>) {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let router = self.host.router();
            let server = AbortOnDropHandle::new(tokio::spawn(async move {
                axum::serve(listener, router).await.unwrap();
            }));
            let mut request = format!("ws://{address}{}", protocol::DEFAULT_HOST_WS_PATH)
                .into_client_request()
                .unwrap();
            request
                .headers_mut()
                .insert("authorization", "Bearer surface-test".parse().unwrap());
            let (socket, _) = connect_async(request).await.unwrap();

            (socket, server)
        }

        async fn chat_command(&self, socket: &mut ChatSocket, verb: &str, payload: Value) -> Value {
            let config = &self.host.state.config;
            let message_id = uuid::Uuid::new_v4().to_string();
            let mut command = json!({
                "schema_version": protocol::HOST_SCHEMA_VERSION,
                "message_id": message_id, "correlation_id": message_id,
                "idempotency_key": message_id, "causation_id": "",
                "house_id": config.house_id, "sender_room": config.room,
                "sender_spirit": config.spirit, "sender_session": config.session,
                "recipient": super::super::HOST_RECIPIENT, "reply_target": config.session,
                "scope": config.scope(), "visibility": "operator", "authority_class": "room_state",
                "created_at": now_rfc3339(),
                "expires_at": (chrono::Utc::now() + chrono::Duration::minutes(1)).to_rfc3339(),
                "max_hops": 1, "source_record_refs": [],
                "projection_id": protocol::CHAT_PROJECTION_ID,
                "command_or_event_type": format!("athanor.chat.{verb}"),
            });
            command[format!("chat_{verb}")] = payload;
            socket.send(Message::Text(command.to_string().into())).await.unwrap();
            let reply = tokio::time::timeout(Duration::from_secs(5), socket.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();

            serde_json::from_str(reply.to_text().unwrap()).unwrap()
        }

        async fn park_chat_write(&self) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
            let (entered, parked) = oneshot::channel();
            let (release, released) = oneshot::channel();
            *self.host.state.chat_write_hook.lock().await = Some(Box::new(move || {
                let _ = entered.send(());
                let _ = released.blocking_recv();
            }));

            (parked, release)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.directory).unwrap();
        }
    }

    #[tokio::test]
    async fn say_snapshot_and_retry_share_the_ring_and_publish_one_delta() {
        let fixture = Fixture::new();
        let mut deltas = fixture.host.state.chat_deltas.subscribe();
        let body = json!({ "text": "Hello House", "sayId": "say-1" });
        let (status, accepted) = fixture.post(CHAT_SAY_PATH, body.clone(), true).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(accepted["accepted"], true);
        assert_eq!(accepted["repeated"], false);
        assert_eq!(accepted["message"]["author"], "operator");
        assert_eq!(accepted["message"]["authorName"], "Sol");
        assert_eq!(accepted["message"]["turnId"], "say-1");
        let delta: Value = serde_json::from_str(&deltas.try_recv().unwrap()).unwrap();
        assert_eq!(delta["messages"][0], accepted["message"]);
        let (status, snapshot) = fixture.post(CHAT_SNAPSHOT_PATH, json!({}), true).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(snapshot["messages"], json!([accepted["message"]]));
        let (status, repeated) = fixture.post(CHAT_SAY_PATH, body, true).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            repeated,
            json!({ "room": "kodo", "accepted": true, "repeated": true, "message": null })
        );
        assert!(matches!(
            deltas.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
        assert_eq!(
            fixture.post(CHAT_SNAPSHOT_PATH, json!({}), true).await.1,
            snapshot
        );
        let (status, room) = fixture.post(ROOM_STATE_PATH, json!({}), true).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            room["chat"],
            json!({ "entries": 1, "lastAt": accepted["message"]["at"] })
        );
        assert!(room.get("routingMode").is_none());
        assert!(room.get("modelDefault").is_none());
        println!("SAY {accepted}\nSNAPSHOT {snapshot}\nROOM {room}");
    }

    #[tokio::test]
    async fn surface_refuses_empty_oversized_and_unauthenticated_requests() {
        let fixture = Fixture::new();
        for body in [
            json!({ "text": "  ", "sayId": "say-1" }),
            json!({ "text": "x".repeat(CHAT_MAX_TEXT_CHARS + 1), "sayId": "say-1" }),
            json!({ "text": "hello", "sayId": "" }),
            json!({ "text": "hello", "sayId": "x".repeat(MAX_SAY_ID_CHARS + 1) }),
        ] {
            let (status, refusal) = fixture.post(CHAT_SAY_PATH, body, true).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert!(refusal["error"].is_string());
        }
        for path in [CHAT_SAY_PATH, CHAT_SNAPSHOT_PATH, ROOM_STATE_PATH] {
            assert_eq!(
                fixture.post(path, json!({}), false).await.0,
                StatusCode::UNAUTHORIZED
            );
        }
        assert_eq!(
            fixture.post(CHAT_SNAPSHOT_PATH, json!({}), true).await.1["messages"],
            json!([])
        );
    }

    #[tokio::test]
    async fn room_state_omits_unreported_options_and_reads_current_values() {
        let fixture = Fixture::new();
        let path = fixture.host.state.config.room_state_path();
        std::fs::write(&path, json!({ "room": "kodo" }).to_string()).unwrap();
        let (status, absent) = fixture.post(ROOM_STATE_PATH, json!({}), true).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            absent,
            json!({
                "room": "kodo", "operator": null, "spirit": null,
                "presences": [], "chat": { "entries": 0, "lastAt": null }
            })
        );
        let root = json!({
            "room": "kodo", "operator": "Sol", "embodiedSpirit": "Kodo",
            "routingMode": { "enabled": false }, "recallPolicy": { "requestedMode": "quiet" },
            "modelDefault": { "model": null }
        });
        std::fs::write(&path, root.to_string()).unwrap();
        let (status, reported) = fixture.post(ROOM_STATE_PATH, json!({}), true).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            reported,
            json!({
                "room": "kodo", "operator": "Sol", "spirit": "Kodo", "routingMode": "off",
                "recallPolicy": { "requestedMode": "quiet" }, "modelDefault": null,
                "presences": [], "chat": { "entries": 0, "lastAt": null }
            })
        );
    }

    #[tokio::test]
    async fn chat_restart_preserves_messages_drafts_and_retry_identity() {
        let mut fixture = Fixture::new();
        let say = json!({ "text": "retained across restart", "sayId": "restart-say" });
        let (status, first) = fixture.post(CHAT_SAY_PATH, say.clone(), true).await;
        assert_eq!(status, StatusCode::OK);
        write_chat(&fixture.host.state, |_, chat, _| {
            chat.draft(
                "Kodo",
                "still composing",
                "restart-say",
                vec![],
                vec![],
                now_rfc3339(),
            )
        })
        .await
        .unwrap();
        let before = fixture.post(CHAT_SNAPSHOT_PATH, json!({}), true).await.1;
        let config = fixture.host.state.config.as_ref().clone();
        fixture.host =
            Host::new(config, None, CancellationToken::new(), TaskTracker::new()).unwrap();
        assert_eq!(
            fixture.post(CHAT_SNAPSHOT_PATH, json!({}), true).await.1,
            before
        );
        let repeated = fixture.post(CHAT_SAY_PATH, say, true).await.1;
        assert_eq!(repeated["repeated"], true);
        let next = fixture
            .post(
                CHAT_SAY_PATH,
                json!({ "text": "after restart", "sayId": "next-say" }),
                true,
            )
            .await
            .1;
        assert_eq!(
            next["message"]["sequence"].as_u64().unwrap(),
            first["message"]["sequence"].as_u64().unwrap() + 1
        );
        write_chat(&fixture.host.state, |_, chat, _| {
            chat.turn(
                "Kodo",
                "settled reply",
                "restart-say",
                vec![],
                vec![],
                protocol::ChatOutcome::Complete,
                now_rfc3339(),
            )
        })
        .await
        .unwrap()
        .unwrap();
        let config = fixture.host.state.config.as_ref().clone();
        fixture.host =
            Host::new(config, None, CancellationToken::new(), TaskTracker::new()).unwrap();
        let settled = fixture.post(CHAT_SNAPSHOT_PATH, json!({}), true).await.1;
        assert_eq!(settled["drafts"], json!([]));
        assert_eq!(settled["messages"][2]["text"], "settled reply");
    }

    #[tokio::test]
    async fn parked_chat_writes_leave_runtime_queries_free_at_every_door() {
        for door in ["http", "say", "turn", "draft"] {
            let fixture = Arc::new(Fixture::new());
            let (parked, release) = fixture.park_chat_write().await;
            let mut deltas = fixture.host.state.chat_deltas.subscribe();
            let (mut socket, server) = fixture.socket().await;
            let writing = fixture.clone();
            let writer = tokio::spawn(async move {
                let _server = server;

                if door == "http" {
                    return writing
                        .post(CHAT_SAY_PATH, json!({ "text": "parked", "sayId": door }), true)
                        .await
                        .1;
                }

                let payload = if door == "say" {
                    json!({ "room": "kodo", "text": "parked", "sayId": door })
                } else {
                    json!({ "room": "kodo", "text": "parked", "turnId": door, "authorName": "Kodo" })
                };

                writing.chat_command(&mut socket, door, payload).await
            });
            tokio::time::timeout(Duration::from_secs(5), parked)
                .await
                .unwrap()
                .unwrap();
            let unpublished = matches!(deltas.try_recv(), Err(TryRecvError::Empty));
            let read = tokio::time::timeout(
                Duration::from_secs(1),
                fixture.host.router().oneshot(
                    Request::builder().uri("/health").body(Body::empty()).unwrap(),
                ),
            )
            .await;
            release.send(()).unwrap();
            let accepted = writer.await.unwrap();
            fixture.host.state.cancellation.cancel();
            fixture.host.state.tasks.close();
            fixture.host.state.tasks.wait().await;

            assert!(unpublished, "{door} published before durability");
            let response = read
                .expect("a parked checkpoint held the room runtime")
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
            assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["status"], "ok");
            if door == "http" {
                assert_eq!(accepted["accepted"], true);
            } else {
                assert_eq!(
                    accepted["command_or_event_type"],
                    protocol::CHAT_COMMAND_ACCEPTED
                );
            }
            let delta: Value = serde_json::from_str(&deltas.try_recv().unwrap()).unwrap();
            assert_eq!(delta["command_or_event_type"], protocol::CHAT_DELTA);
            let entry = if door == "draft" {
                &delta["drafts"][0]
            } else {
                &delta["messages"][0]
            };
            assert_eq!(entry["text"], "parked");
            assert_eq!(entry["turnId"], door);
        }
    }

    #[tokio::test]
    async fn cancelled_chat_request_keeps_durability_publication_and_shutdown_together() {
        let fixture = Arc::new(Fixture::new());
        let (parked, release) = fixture.park_chat_write().await;
        let mut deltas = fixture.host.state.chat_deltas.subscribe();
        let writing = fixture.clone();
        let writer = tokio::spawn(async move {
            writing
                .post(
                    CHAT_SAY_PATH,
                    json!({ "text": "survives disconnect", "sayId": "cancelled" }),
                    true,
                )
                .await
        });
        tokio::time::timeout(Duration::from_secs(5), parked)
            .await
            .unwrap()
            .unwrap();
        writer.abort();
        assert!(writer.await.unwrap_err().is_cancelled());
        fixture.host.state.cancellation.cancel();
        fixture.host.state.tasks.close();
        let joined_early = {
            let waiting = fixture.host.state.tasks.wait();
            tokio::pin!(waiting);
            futures_util::poll!(waiting.as_mut()).is_ready()
        };
        release.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(5), fixture.host.state.tasks.wait())
            .await
            .unwrap();

        assert!(!joined_early, "room shutdown abandoned an admitted checkpoint");
        let delta: Value = serde_json::from_str(&deltas.try_recv().unwrap()).unwrap();
        assert_eq!(delta["messages"][0]["turnId"], "cancelled");
        assert_eq!(delta["messages"][0]["sequence"], 0);
        let mut fixture = Arc::try_unwrap(fixture).ok().unwrap();
        let config = fixture.host.state.config.as_ref().clone();
        fixture.host = Host::new(config, None, CancellationToken::new(), TaskTracker::new()).unwrap();
        let snapshot = fixture.post(CHAT_SNAPSHOT_PATH, json!({}), true).await.1;
        assert_eq!(snapshot["messages"], delta["messages"]);
        let mut replay_deltas = fixture.host.state.chat_deltas.subscribe();
        let repeated = fixture
            .post(
                CHAT_SAY_PATH,
                json!({ "text": "survives disconnect", "sayId": "cancelled" }),
                true,
            )
            .await
            .1;
        assert_eq!(repeated["repeated"], true);
        assert_eq!(replay_deltas.try_recv(), Err(TryRecvError::Empty));
    }

    #[tokio::test]
    async fn queued_chat_request_belongs_to_room_shutdown_before_pool_admission() {
        let fixture = Arc::new(Fixture::new());
        let (parked, release) = fixture.park_chat_write().await;
        let writing = fixture.clone();
        let first = tokio::spawn(async move {
            writing
                .post(CHAT_SAY_PATH, json!({ "text": "first", "sayId": "first" }), true)
                .await
        });
        tokio::time::timeout(Duration::from_secs(5), parked)
            .await
            .unwrap()
            .unwrap();
        let queued = fixture.post(
            CHAT_SAY_PATH,
            json!({ "text": "queued", "sayId": "queued" }),
            true,
        );
        tokio::pin!(queued);
        assert!(futures_util::poll!(queued.as_mut()).is_pending());
        fixture.host.state.cancellation.cancel();
        fixture.host.state.tasks.close();
        release.send(()).unwrap();
        assert_eq!(first.await.unwrap().0, StatusCode::OK);
        let waiting = fixture.host.state.tasks.wait();
        tokio::pin!(waiting);
        let joined_early = futures_util::poll!(waiting.as_mut()).is_ready();
        let (accepted, ()) = tokio::join!(queued, waiting);

        assert!(!joined_early, "shutdown forgot the queued request");
        assert_eq!(accepted.0, StatusCode::OK);
        assert_eq!(accepted.1["message"]["sequence"], 1);
    }

    #[tokio::test]
    async fn a_stale_room_router_cannot_write_chat_after_shutdown() {
        let fixture = Fixture::new();
        let router = fixture.host.router();
        let state = &fixture.host.state;
        let mut deltas = state.chat_deltas.subscribe();
        state.cancellation.cancel();
        state.tasks.close();
        state.tasks.wait().await;

        let request = Request::post(CHAT_SAY_PATH)
            .header("content-type", "application/json")
            .header("authorization", "Bearer surface-test")
            .body(Body::from(r#"{"text":"late write","sayId":"late"}"#))
            .unwrap();
        let response = router.oneshot(request).await.unwrap();

        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(deltas.try_recv(), Err(TryRecvError::Empty));
        assert!(!state.config.state_dir.join("chat.json").exists());
    }

    #[tokio::test]
    async fn websocket_chat_failure_preserves_draft_sequence_and_cross_transport_retry() {
        let mut fixture = Fixture::new();
        let say = json!({ "text": "question", "sayId": "shared-id" });
        let first = fixture.post(CHAT_SAY_PATH, say.clone(), true).await.1;
        assert_eq!(first["message"]["sequence"], 0);
        let (mut socket, _server) = fixture.socket().await;
        let mut deltas = fixture.host.state.chat_deltas.subscribe();
        let ws_say = json!({ "room": "kodo", "text": "question", "sayId": "shared-id" });
        let accepted = fixture.chat_command(&mut socket, "say", ws_say).await;
        assert_eq!(
            accepted["command_or_event_type"],
            protocol::CHAT_COMMAND_ACCEPTED
        );
        assert_eq!(deltas.try_recv(), Err(TryRecvError::Empty));
        let draft = json!({ "room": "kodo", "text": "composing", "turnId": "shared-id", "authorName": "Kodo" });
        let accepted = fixture.chat_command(&mut socket, "draft", draft.clone()).await;
        assert_eq!(
            accepted["command_or_event_type"],
            protocol::CHAT_COMMAND_ACCEPTED
        );
        let delta: Value = serde_json::from_str(&deltas.try_recv().unwrap()).unwrap();
        assert_eq!(delta["drafts"][0]["text"], "composing");
        let before = fixture.post(CHAT_SNAPSHOT_PATH, json!({}), true).await.1;

        for (file, verb, payload) in [
            (
                "chat-drafts.json",
                "draft",
                json!({ "room": "kodo", "text": "failed update", "turnId": "shared-id", "authorName": "Kodo" }),
            ),
            (
                "chat.json",
                "turn",
                json!({ "room": "kodo", "text": "answer", "turnId": "shared-id", "authorName": "Kodo" }),
            ),
            (
                "chat.json",
                "say",
                json!({ "room": "kodo", "text": "new question", "sayId": "retry-after-failure" }),
            ),
        ] {
            let path = fixture.host.state.config.state_dir.join(file);
            let saved = path.with_extension("saved");
            std::fs::rename(&path, &saved).unwrap();
            std::fs::create_dir(&path).unwrap();
            let refused = fixture.chat_command(&mut socket, verb, payload).await;
            assert_eq!(
                refused["command_or_event_type"],
                protocol::CHAT_COMMAND_REFUSED
            );
            assert_eq!(refused["failure"]["code"], "chat_write_failed");
            assert_eq!(deltas.try_recv(), Err(TryRecvError::Empty), "{verb} published a refused write");
            assert_eq!(
                fixture.post(CHAT_SNAPSHOT_PATH, json!({}), true).await.1,
                before
            );
            std::fs::remove_dir(&path).unwrap();
            std::fs::rename(&saved, &path).unwrap();
        }

        let turn = json!({ "room": "kodo", "text": "answer", "turnId": "shared-id", "authorName": "Kodo" });
        let accepted = fixture.chat_command(&mut socket, "turn", turn.clone()).await;
        assert_eq!(
            accepted["command_or_event_type"],
            protocol::CHAT_COMMAND_ACCEPTED
        );
        let delta: Value = serde_json::from_str(&deltas.try_recv().unwrap()).unwrap();
        assert_eq!(
            delta["messages"][0]["sequence"], 1,
            "refused writes consumed sequence"
        );
        assert_eq!(delta["messages"][0]["authorName"], "Kodo");
        for (verb, payload) in [("draft", draft), ("turn", turn)] {
            let repeated = fixture.chat_command(&mut socket, verb, payload).await;
            assert_eq!(
                repeated["command_or_event_type"],
                protocol::CHAT_COMMAND_ACCEPTED
            );
            assert_eq!(deltas.try_recv(), Err(TryRecvError::Empty), "a repeated {verb} published again");
        }
        assert_eq!(fixture.post(CHAT_SAY_PATH, say, true).await.1["repeated"], true);
        let next = fixture
            .post(
                CHAT_SAY_PATH,
                json!({ "text": "new question", "sayId": "retry-after-failure" }),
                true,
            )
            .await
            .1;
        assert_eq!(next["message"]["sequence"], 2);
        let settled = fixture.post(CHAT_SNAPSHOT_PATH, json!({}), true).await.1;
        assert_eq!(settled["drafts"], json!([]));
        socket.close(None).await.unwrap();
        fixture.host.state.cancellation.cancel();
        fixture.host.state.tasks.close();
        fixture.host.state.tasks.wait().await;
        let config = fixture.host.state.config.as_ref().clone();
        fixture.host = Host::new(config, None, CancellationToken::new(), TaskTracker::new()).unwrap();
        assert_eq!(
            fixture.post(CHAT_SNAPSHOT_PATH, json!({}), true).await.1,
            settled
        );
        let repeated = fixture
            .post(
                CHAT_SAY_PATH,
                json!({ "text": "new question", "sayId": "retry-after-failure" }),
                true,
            )
            .await
            .1;
        assert_eq!(repeated["repeated"], true);
    }

    #[tokio::test]
    async fn failed_chat_save_is_not_accepted_or_broadcast() {
        let fixture = Fixture::new();
        let mut deltas = fixture.host.state.chat_deltas.subscribe();
        std::fs::create_dir(fixture.host.state.config.state_dir.join("chat.json")).unwrap();
        let (status, _) = fixture
            .post(
                CHAT_SAY_PATH,
                json!({ "text": "must not appear", "sayId": "failed-say" }),
                true,
            )
            .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            fixture.post(CHAT_SNAPSHOT_PATH, json!({}), true).await.1["messages"],
            json!([])
        );
        assert!(matches!(
            deltas.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
    }

    #[tokio::test]
    async fn failed_draft_save_preserves_the_accepted_draft_across_restart() {
        let mut fixture = Fixture::new();
        write_chat(&fixture.host.state, |_, chat, _| {
            chat.draft(
                "Kodo",
                "accepted draft",
                "draft-1",
                vec![],
                vec![],
                now_rfc3339(),
            )
        })
        .await
        .unwrap()
        .unwrap();
        let before = fixture.post(CHAT_SNAPSHOT_PATH, json!({}), true).await.1;
        let path = fixture.host.state.config.state_dir.join("chat-drafts.json");
        let saved = path.with_file_name("chat-drafts.saved");
        std::fs::rename(&path, &saved).unwrap();
        std::fs::create_dir(&path).unwrap();
        let result = write_chat(&fixture.host.state, |_, chat, _| {
            chat.draft(
                "Kodo",
                "refused update",
                "draft-1",
                vec![],
                vec![],
                now_rfc3339(),
            )
        })
        .await;
        assert!(result.is_err());
        assert_eq!(
            fixture.post(CHAT_SNAPSHOT_PATH, json!({}), true).await.1,
            before
        );
        std::fs::remove_dir(&path).unwrap();
        std::fs::rename(&saved, &path).unwrap();
        let config = fixture.host.state.config.as_ref().clone();
        fixture.host =
            Host::new(config, None, CancellationToken::new(), TaskTracker::new()).unwrap();
        assert_eq!(
            fixture.post(CHAT_SNAPSHOT_PATH, json!({}), true).await.1,
            before
        );
    }

    #[tokio::test]
    async fn conversation_log_refuses_a_foreign_filesystem_root() {
        let fixture = Fixture::new();
        let foreign = fixture.directory.join("foreign");
        std::fs::create_dir(&foreign).unwrap();
        for (directory, rejected) in [(&foreign, true), (&fixture.directory, false)] {
            let message_id = uuid::Uuid::new_v4().to_string();
            let config = &fixture.host.state.config;
            let command = json!({
                "schema_version": protocol::HOST_SCHEMA_VERSION,
                "message_id": message_id, "correlation_id": message_id,
                "idempotency_key": message_id, "causation_id": "",
                "house_id": config.house_id, "sender_room": config.room,
                "sender_spirit": config.spirit, "sender_session": config.session,
                "recipient": super::super::HOST_RECIPIENT, "reply_target": config.session,
                "scope": config.scope(), "visibility": "operator", "authority_class": "room_state",
                "created_at": now_rfc3339(),
                "expires_at": (chrono::Utc::now() + chrono::Duration::minutes(1)).to_rfc3339(),
                "max_hops": 1, "source_record_refs": [],
                "projection_id": protocol::SHELL_PROJECTION_ID,
                "command_or_event_type": protocol::SHELL_CONVERSATION_LOG,
                "conversation_request": {
                    "roomDir": directory, "sessionId": config.session, "persist": true, "messages": []
                }
            });
            let response =
                super::super::process_text(&fixture.host.state, &command.to_string()).await;
            let event: Value = serde_json::from_str(&response.direct[0]).unwrap();
            if rejected {
                assert_eq!(event["result"]["status"], "rejected");
                assert_eq!(std::fs::read_dir(&foreign).unwrap().count(), 0);
            } else {
                assert_eq!(event["result"]["errors"], json!([]));
            }
        }
    }
}
