mod context_session;
mod native_commands;
#[path = "portable.rs"]
mod portable;
pub use portable::reference_span;
#[path = "surface.rs"]
mod surface;

use crate::chat::ChatLog;
use crate::config::{HOST_RECIPIENT, HostConfig};
use crate::insula::InsulaHost;
use crate::panel::PanelHost;
use crate::policy::{RecallPolicySession, apply_requested_mode};
use crate::presence::{PresenceRuntime, PresenceRuntimeError, host_capabilities};
use crate::receipt::{ReceiptIngest, ReceiptTracker};
use crate::routing::{
    DispatchRequest, StoredPage, familiar_status, house_dispatch, lane_status, load_spellbook,
    spellbook_write_errors,
};
use crate::store::{
    DurableReceipt, HostDurableStore, PolicyCheckpoint, ProjectionCursor, RoomIdentity,
    RoomStateStore, body_hash, state_hash, timestamp,
};
use crate::viewport::{ViewportSession, apply_viewport};
use akasha::insula_writer::{EmitterSpan, defer_span, end_span, record_point, start_span};
use akasha::{
    AppError, Config as SubstrateConfig, LessonFamily, LessonQueryParams, OutcomeClass,
    TrustedBinding, hallway_inbox, hallway_knock_claim, hallway_knock_settle, lesson_query,
    presence_session_close, presence_session_load, presence_session_open,
    presence_session_write_ledger, recall, validate_trusted_binding,
};
use axum::extract::ws::{Message, WebSocket};
use axum::extract::{State, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use hearth::context::analyze_context;
use hearth::conversation::{
    ConversationTurn, conversation_turns, is_fresh_conversation, logged_turn,
    source_ledger_directory, source_ledger_entry, source_ledger_path, transcript_debug_path,
    transcript_entry, transcript_path, turn_key, turn_label, turn_marker,
};
use hearth::hallway::{HallwayInboxRequest, HallwayKnockClaimRequest, HallwayKnockSettleRequest};
use hearth::lineage::{QuestLifecycle, normalize_lifecycle_memory, normalize_quest_memories};
use hearth::triggers::{process_lesson_plan, process_lesson_reminder};
use origami::cranes::broker::{
    ACK_WAIT, MAX_ACK_PENDING, MAX_BATCH, MAX_DELIVER, MAX_EXPIRES, NUM_REPLICAS,
    RECEIPT_STREAM_NAME, RECEIPT_SUBJECT,
};
use protocol::{
    AKASHA_COMMAND_FAILED, AKASHA_LESSON_RESULT, AKASHA_PROJECTION_ID, AKASHA_RECALL_RESULT,
    AkashaLessonFamily, AkashaLessonQueryPayload, AkashaLessonResultEvent,
    AkashaRecallQueryPayload, AkashaRecallResultEvent, CHAT_COMMAND_ACCEPTED, CHAT_COMMAND_REFUSED,
    CHAT_DELTA, CHAT_PROJECTION_ID, CHAT_SNAPSHOT, CHAT_SUBSCRIBE, COMMAND_REFUSED,
    CONTEXT_ANALYZED, CONTEXT_PROJECTION_ID, CONTEXT_VIEWPORTED, ChatDraft, ChatEvent, ChatMessage,
    ClientCommand, CommandMeta, CommandOutcomeEvent, ContextAnalysisEvent, ContextViewportEvent,
    ConversationLogRequest, DEFAULT_HOST_WS_PATH, DeltaEvent, EventMeta, Failure, FailureClass,
    HALLWAY_INBOX_PROJECTED, HALLWAY_KNOCK_CLAIMED, HALLWAY_KNOCK_COMMAND_FAILED,
    HALLWAY_KNOCK_COMMAND_REFUSED, HALLWAY_KNOCK_SETTLED, HALLWAY_PROJECTION_ID,
    HOST_SCHEMA_VERSION, HallwayInboxProjectionEvent, HallwayKnockClaimedEvent,
    HallwayKnockSettledEvent, LINEAGE_NORMALIZED, LINEAGE_PROJECTION_ID, LineageResultEvent,
    PAPER_BOAT_RECEIPT_PROJECTION_ID, PAPER_BOAT_RECEIPT_SNAPSHOT, PAPER_BOAT_RECEIPT_SUBSCRIBE,
    PRESENCE_CLOSED, PRESENCE_COMMAND_REFUSED, PRESENCE_COMPILED, PRESENCE_OPENED,
    PRESENCE_PROJECTION_ID, PRESENCE_SETTLED, PaperBoatReceiptEvent, PaperBoatReceiptState,
    PresenceResultEvent, RECALL_POLICY_COMMAND_ACCEPTED, RECALL_POLICY_COMMAND_FAILED,
    RECALL_POLICY_COMMAND_REFUSED, RECALL_POLICY_DELTA, RECALL_POLICY_PROJECTION_ID,
    RECALL_POLICY_SNAPSHOT, RECALL_POLICY_SUBSCRIBE, ROUTING_PROJECTION_ID, ROUTING_RESULT,
    RecallParams, RecallPolicyDecision, RecallPolicyMutation, RecallPolicyState,
    RoutingResultEvent, SHELL_PROJECTION_ID, SHELL_RESULT, ShellResultEvent, SnapshotEvent,
    command_projection, parse_client_command,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use summoning::presence::{
    PresenceAuthentication, PresenceBinding, PresenceCloseRequest, PresenceLedger,
    PresenceOpenRequest, PresenceResult, PresenceSettleRequest, PresenceTurnRequest,
};
use tokio::sync::{Mutex, broadcast};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use uuid::Uuid;

// Idle doormen report liveness once per Host, not once per session or poll.
// There is no poll-count column: bytes/tokens/drop_count retain their units;
// Vitals event_count measures these five-minute heartbeat points instead.
const KNOCK_POLL_OBSERVATION_WINDOW: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
struct KnockPollObservations {
    last_summary: Option<Instant>,
    was_nonempty: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum KnockPollObservation {
    ClaimSpan,
    PollPoint,
    Quiet,
}
// A cancelled claim may already have acquired a candidate. Only a completed
// empty result may discard its deferred span; cancellation remains visible.
struct PendingKnockObservation(Option<EmitterSpan>);

impl Drop for PendingKnockObservation {
    fn drop(&mut self) {
        end_span(self.0.take(), OutcomeClass::Error, Some("claim_aborted"));
    }
}

impl KnockPollObservations {
    fn observe(&mut self, nonempty: bool, now: Instant) -> KnockPollObservation {
        let changed_to_empty = self.was_nonempty && !nonempty;
        self.was_nonempty = nonempty;
        if nonempty || changed_to_empty {
            return KnockPollObservation::ClaimSpan;
        }
        if self
            .last_summary
            .is_none_or(|last| now.saturating_duration_since(last) >= KNOCK_POLL_OBSERVATION_WINDOW)
        {
            self.last_summary = Some(now);
            KnockPollObservation::PollPoint
        } else {
            KnockPollObservation::Quiet
        }
    }
}

struct RuntimeState {
    projection: RecallPolicyState,
    sessions: HashMap<String, RecallPolicySession>,
    presence: PresenceRuntime,
    viewport_sessions: HashMap<String, ViewportSession>,
    hallway_inbox_fingerprints: HashMap<String, String>,
    hallway_subscriptions: HashMap<String, (CommandMeta, usize)>,
    knock_poll: KnockPollObservations,
    chat: ChatLog,
    cursor: ProjectionCursor,
    durable: HostDurableStore,
}

#[derive(Clone)]
struct AppState {
    config: Arc<HostConfig>,
    room_store: RoomStateStore,
    runtime: Arc<Mutex<RuntimeState>>,
    context_sessions: Arc<Mutex<context_session::ContextSessions>>,
    giga: Arc<Mutex<crate::organ::GigaRoomWorker>>,
    orihon: crate::organ::orihon::live::Room,
    hallway_pool: Option<PgPool>,
    insula_binding: Arc<TrustedBinding>,
    insula: InsulaHost,
    panel: PanelHost,
    cancellation: CancellationToken,
    tasks: TaskTracker,
    deltas: broadcast::Sender<String>,
    receipts: broadcast::Sender<String>,
    chat_deltas: broadcast::Sender<String>,
    hallway_deltas: broadcast::Sender<(String, String)>,
    hallway_operations: Arc<tokio::sync::Semaphore>,
    receipt_tracker: Arc<Mutex<ReceiptTracker>>,
    portable: Arc<Mutex<portable::Registry>>,
}

fn host_insula_binding(config: &HostConfig) -> Result<TrustedBinding, String> {
    let binding = TrustedBinding {
        house_id: config.house_id.clone(),
        room: config.room.clone(),
        spirit: config.spirit.clone(),
        session_id: format!("host:{}", config.room),
    };
    validate_trusted_binding(&binding).map_err(|error| error.to_string())?;
    Ok(binding)
}

pub(crate) struct Host {
    state: AppState,
}

impl Host {
    // [host/pool/shared] [host/state/room] [host/lifetime/shutdown]
    pub(crate) fn new(
        config: HostConfig,
        pool: Option<PgPool>,
        cancellation: CancellationToken,
        tasks: TaskTracker,
    ) -> Result<Self, String> {
        let insula_binding = Arc::new(host_insula_binding(&config)?);
        let insula = InsulaHost::new(&config, pool.clone(), insula_binding.clone())?;
        let panel = PanelHost::new(&config, pool.clone(), insula_binding.clone());
        let room_store = RoomStateStore::new(config.room_state_path(), config.room.clone())
            .with_house_dir(config.house_dir.clone());
        room_store.migrate_legacy_files(&config.room_dir)?;
        let (
            durable,
            PolicyCheckpoint {
                projection,
                cursor,
                mut sessions,
            },
        ) = HostDurableStore::open(&config.state_dir, &room_store)?;
        let chat = ChatLog::open(&config.state_dir.join("chat.json"))?;
        if sessions.is_empty() {
            sessions.insert(
                config.session.clone(),
                RecallPolicySession::from_projection(&projection),
            );
        }
        let (deltas, _) = broadcast::channel(64);
        let (receipts, _) = broadcast::channel(64);
        let (chat_deltas, _) = broadcast::channel(64);
        let (hallway_deltas, _) = broadcast::channel(64);
        let receipt_tracker = Arc::new(Mutex::new(ReceiptTracker::new(
            config.akasha_enabled(),
            config.nats_url.is_some(),
        )));
        let portable_registry = portable::Registry::load(&config.state_dir)?;
        Ok(Self {
            state: AppState {
                config: Arc::new(config),
                room_store,
                runtime: Arc::new(Mutex::new(RuntimeState {
                    projection,
                    sessions,
                    presence: PresenceRuntime::default(),
                    viewport_sessions: HashMap::new(),
                    hallway_inbox_fingerprints: HashMap::new(),
                    hallway_subscriptions: HashMap::new(),
                    knock_poll: KnockPollObservations::default(),
                    chat,
                    cursor,
                    durable,
                })),
                context_sessions: Arc::new(Mutex::new(context_session::ContextSessions::default())),
                giga: Arc::new(Mutex::new(crate::organ::GigaRoomWorker::default())),
                orihon: crate::organ::orihon::live::Room::default(),
                hallway_pool: pool,
                insula,
                panel,
                insula_binding,
                cancellation,
                tasks,
                deltas,
                receipts,
                chat_deltas,
                hallway_deltas,
                hallway_operations: Arc::new(tokio::sync::Semaphore::new(4)),
                receipt_tracker,
                portable: Arc::new(Mutex::new(portable_registry)),
            },
        })
    }

    pub(crate) fn spawn_receipt_bridge(&self) {
        self.state.tasks.spawn(crate::organ::serve_giga(
            (*self.state.config).clone(),
            self.state.hallway_pool.clone(),
            self.state.giga.clone(),
            self.state.cancellation.clone(),
        ));
        self.state.tasks.spawn(crate::organ::orihon::live::serve(
            self.state.orihon.clone(),
            (*self.state.config).clone(),
            self.state.hallway_pool.clone(),
            registered_conversations(self.state.portable.clone()),
            self.state.cancellation.clone(),
        ));
        if let Some(url) = self.state.config.nats_url.clone() {
            self.state
                .tasks
                .spawn(run_receipt_bridge(self.state.clone(), url));
        }
        self.state
            .tasks
            .spawn(run_hallway_bridge(self.state.clone()));
    }

    // [host/routing] [security/auth]
    pub(crate) fn router(&self) -> Router {
        Router::new()
            .route("/health", get(health))
            .route(DEFAULT_HOST_WS_PATH, get(upgrade))
            .with_state(self.state.clone())
            .merge(self.state.insula.router())
            .merge(self.state.panel.router())
            .merge(surface::router(self.state.clone()))
            .merge(portable::router(self.state.clone()))
    }
}

/// The conversations this Host still registers, read by the room's Orihon live owner: a fold
/// session that left them no longer takes part.
fn registered_conversations(
    portable: Arc<Mutex<portable::Registry>>,
) -> crate::organ::orihon::live::Registered {
    Box::new(
        move || -> futures_util::future::BoxFuture<'static, Vec<String>> {
            let portable = portable.clone();
            Box::pin(async move { portable.lock().await.live_conversations() })
        },
    )
}

async fn health(State(state): State<AppState>) -> Json<Value> {
    let runtime = state.runtime.lock().await;
    let receipt_health = state.receipt_tracker.lock().await.health();
    Json(json!({
        "status": "ok",
        "schema_version": HOST_SCHEMA_VERSION,
        "hostApi": protocol::HOST_API_VERSION,
        "websocket_path": format!("{}{DEFAULT_HOST_WS_PATH}", state.config.room_path()),
        "projection_id": RECALL_POLICY_PROJECTION_ID,
        "version": runtime.cursor.version,
        "sequence": runtime.cursor.sequence,
        "state_hash": runtime.cursor.state_hash,
        "akasha_delivery": receipt_health,
        "insula": state.insula.health(),
    }))
}

async fn upgrade(
    State(state): State<AppState>,
    headers: HeaderMap,
    websocket: WebSocketUpgrade,
) -> Response {
    if !authorized(&headers, &state.config.bearer_token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "error": "unauthenticated",
                "diagnostic": "Authorization: Bearer <token> is required"
            })),
        )
            .into_response();
    }
    let tracker = state.tasks.clone();
    websocket
        .on_upgrade(move |socket| async move {
            let task = tracker.spawn(handle_socket(socket, state));
            let _ = task.await;
        })
        .into_response()
}

pub(crate) fn authorized(headers: &HeaderMap, expected: &str) -> bool {
    let Some(value) = headers.get(header::AUTHORIZATION) else {
        return false;
    };
    let Ok(value) = value.to_str() else {
        return false;
    };
    let Some(candidate) = value.strip_prefix("Bearer ") else {
        return false;
    };
    constant_time_equal(candidate.as_bytes(), expected.as_bytes())
}

fn constant_time_equal(left: &[u8], right: &[u8]) -> bool {
    let mut difference = left.len() ^ right.len();
    let longest = left.len().max(right.len());
    for index in 0..longest {
        let a = left.get(index).copied().unwrap_or(0);
        let b = right.get(index).copied().unwrap_or(0);
        difference |= usize::from(a ^ b);
    }
    difference == 0
}

async fn handle_socket(socket: WebSocket, state: AppState) {
    let mut session = None;
    handle_socket_inner(socket, state.clone(), &mut session).await;
    set_hallway_subscription(&state, &mut session, None).await;
}

async fn set_hallway_subscription(
    state: &AppState,
    current: &mut Option<String>,
    next: Option<String>,
) {
    if *current == next {
        return;
    }
    let mut runtime = state.runtime.lock().await;
    if let Some(previous) = current.take() {
        if let Some((_, count)) = runtime.hallway_subscriptions.get_mut(&previous) {
            *count -= 1;
            if *count == 0 {
                runtime.hallway_subscriptions.remove(&previous);
            }
        }
    }
    if let Some(session) = next {
        if let Some((_, count)) = runtime.hallway_subscriptions.get_mut(&session) {
            *count += 1;
            *current = Some(session);
        }
    }
}

async fn cancellable_request(
    state: &AppState,
    text: &str,
    sink: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    source: &mut futures_util::stream::SplitStream<WebSocket>,
) -> Option<Responses> {
    let pending = process_text(state, text);
    tokio::pin!(pending);
    loop {
        tokio::select! {
            result = &mut pending => return Some(result),
            _ = state.cancellation.cancelled() => return None,
            incoming = source.next() => match incoming {
                Some(Ok(Message::Ping(payload))) => {
                    if sink.send(Message::Pong(payload)).await.is_err() {
                        return None;
                    }
                }
                Some(Ok(Message::Pong(_))) => {}
                _ => return None,
            },
        }
    }
}

async fn handle_socket_inner(
    socket: WebSocket,
    state: AppState,
    hallway_session: &mut Option<String>,
) {
    let (mut sink, mut source) = socket.split();
    let mut deltas = state.deltas.subscribe();
    let mut receipts = state.receipts.subscribe();
    let mut recall_subscribed = false;
    let mut receipts_subscribed = false;
    let mut chat_deltas = state.chat_deltas.subscribe();
    let mut chat_subscribed = false;
    let mut hallway_deltas = state.hallway_deltas.subscribe();
    loop {
        tokio::select! {
            _ = state.cancellation.cancelled() => {
                let _ = sink.send(Message::Close(None)).await;
                return;
            }
            broadcast = hallway_deltas.recv(), if hallway_session.is_some() => {
                match broadcast {
                    Ok((session, text)) if hallway_session.as_ref() == Some(&session) => {
                        let fingerprint = serde_json::from_str::<Value>(&text).ok().and_then(|event| {
                            (event["command_or_event_type"] == HALLWAY_INBOX_PROJECTED)
                                .then(|| event["state_hash"].as_str().map(str::to_owned)).flatten()
                        });
                        if sink.send(Message::Text(text.into())).await.is_err() { return; }
                        if let Some(fingerprint) = fingerprint {
                            state.runtime.lock().await.hallway_inbox_fingerprints.insert(session, fingerprint);
                        }
                    }
                    Ok(_) => {}
                    Err(_) => return,
                }
            }
            broadcast = deltas.recv(), if recall_subscribed => {
                match broadcast {
                    Ok(text) => {
                        if sink.send(Message::Text(text.into())).await.is_err() {
                            return;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let lagged = Failure::new(
                            FailureClass::Conflict,
                            "delta_stream_lagged",
                            "projection delta stream lagged; resync required",
                        );
                        let text = diagnostic_refusal(&state, Some(RECALL_POLICY_PROJECTION_ID), lagged).await;
                        let _ = sink.send(Message::Text(text.into())).await;
                        return;
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
            broadcast = receipts.recv(), if receipts_subscribed => {
                match broadcast {
                    Ok(text) => {
                        if sink.send(Message::Text(text.into())).await.is_err() {
                            return;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => return,
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
            broadcast = chat_deltas.recv(), if chat_subscribed => {
                match broadcast {
                    Ok(text) => {
                        if sink.send(Message::Text(text.into())).await.is_err() {
                            return;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let lagged = Failure::new(
                            FailureClass::Conflict,
                            "delta_stream_lagged",
                            "chat delta stream lagged; resubscribe required",
                        );
                        let text = diagnostic_refusal(&state, Some(CHAT_PROJECTION_ID), lagged).await;
                        let _ = sink.send(Message::Text(text.into())).await;
                        return;
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
            incoming = source.next() => {
                let Some(incoming) = incoming else { return; };
                match incoming {
                    Ok(Message::Text(text)) => {
                        let envelope = serde_json::from_str::<Value>(text.as_str()).ok();
                        let requested = envelope.as_ref()
                            .and_then(|value| value.get("command_or_event_type"))
                            .and_then(Value::as_str);
                        let read_only_organ = requested == Some(protocol::ORGAN_CALL)
                            && envelope.as_ref()
                                .and_then(|value| value.pointer("/organ_request/operation"))
                                .and_then(|operation| protocol::organ::OrganOperation::deserialize(operation).ok())
                                .is_some_and(protocol::organ::OrganOperation::is_read_only);
                        let cancellable = read_only_organ
                            || matches!(requested, Some(protocol::JUDGMENT_RUN | protocol::CONTEXT_PREPARE | protocol::CONTEXT_LESSON_PLAN));
                        let responses = if cancellable {
                            let Some(responses) = cancellable_request(&state, text.as_str(), &mut sink, &mut source).await else {
                                return;
                            };
                            responses
                        } else {
                            process_text(&state, text.as_str()).await
                        };
                        if requested.as_deref() == Some(RECALL_POLICY_SUBSCRIBE)
                            && contains_event(&responses.direct, RECALL_POLICY_SNAPSHOT)
                        {
                            recall_subscribed = true;
                        }
                        if requested.as_deref() == Some(PAPER_BOAT_RECEIPT_SUBSCRIBE)
                            && contains_event(&responses.direct, PAPER_BOAT_RECEIPT_SNAPSHOT)
                        {
                            receipts_subscribed = true;
                        }
                        if requested.as_deref() == Some(CHAT_SUBSCRIBE)
                            && contains_event(&responses.direct, CHAT_SNAPSHOT)
                        {
                            chat_subscribed = true;
                        }
                        if contains_event(&responses.direct, HALLWAY_INBOX_PROJECTED) {
                            let session = serde_json::from_str::<Value>(text.as_str()).ok()
                                .and_then(|value| value.get("sender_session").and_then(Value::as_str).map(str::to_owned));
                            set_hallway_subscription(&state, hallway_session, session).await;
                        }
                        for response in responses.direct {
                            if sink.send(Message::Text(response.into())).await.is_err() {
                                return;
                            }
                        }
                        if let Some(delta) = responses.delta {
                            let _ = state.deltas.send(delta);
                        }
                    }
                    Ok(Message::Close(_)) => return,
                    Ok(Message::Ping(payload)) => {
                        if sink.send(Message::Pong(payload)).await.is_err() { return; }
                    }
                    Ok(Message::Pong(_)) => {}
                    Ok(Message::Binary(_)) => {
                        let binary = Failure::new(
                            FailureClass::InputRefused,
                            "binary_message_unsupported",
                            "binary WebSocket messages are not accepted",
                        );
                        let text = diagnostic_refusal(&state, None, binary).await;
                        if sink.send(Message::Text(text.into())).await.is_err() { return; }
                    }
                    Err(_) => return,
                }
            }
        }
    }
}

fn contains_event(events: &[String], event_type: &str) -> bool {
    events.iter().any(|event| {
        serde_json::from_str::<Value>(event)
            .ok()
            .and_then(|value| {
                value
                    .get("command_or_event_type")
                    .and_then(Value::as_str)
                    .map(|kind| kind == event_type)
            })
            .unwrap_or(false)
    })
}

fn semantic_command_hash(raw: &Value) -> Result<String, String> {
    let mut semantic = raw.clone();
    let object = semantic
        .as_object_mut()
        .ok_or_else(|| "command envelope must be a JSON object".to_string())?;
    for field in [
        "message_id",
        "correlation_id",
        "causation_id",
        "reply_target",
        "idempotency_key",
        "created_at",
        "expires_at",
        "max_hops",
    ] {
        object.remove(field);
    }
    body_hash(&semantic)
}

struct Responses {
    direct: Vec<String>,
    delta: Option<String>,
}

async fn process_text(state: &AppState, text: &str) -> Responses {
    let raw: Value = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(error) => {
            let failure = Failure::new(
                FailureClass::InputRefused,
                "malformed_command",
                format!("malformed JSON command: {error}"),
            );
            return Responses {
                direct: vec![diagnostic_refusal(state, None, failure).await],
                delta: None,
            };
        }
    };
    let projection = raw
        .get("command_or_event_type")
        .and_then(Value::as_str)
        .and_then(command_projection);
    let command_hash = match semantic_command_hash(&raw) {
        Ok(hash) => hash,
        Err(message) => {
            let failure = Failure::new(FailureClass::InputRefused, "malformed_command", message);
            return Responses {
                direct: vec![diagnostic_refusal(state, projection, failure).await],
                delta: None,
            };
        }
    };
    let command = match parse_client_command(raw) {
        Ok(command) => command,
        Err(error) => {
            let failure = Failure::new(FailureClass::InputRefused, "invalid_command", error.reason);
            let event = command_refusal(
                state,
                None,
                &error.message_id,
                &error.idempotency_key,
                projection,
                failure,
            )
            .await;
            return Responses {
                direct: vec![serialize(&event)],
                delta: None,
            };
        }
    };
    if let Err(failure) = validate_command(state, &command) {
        let meta = command.meta();
        let event = command_refusal(
            state,
            Some(meta),
            &meta.message_id,
            &meta.idempotency_key,
            projection,
            failure,
        )
        .await;
        return Responses {
            direct: vec![serialize(&event)],
            delta: None,
        };
    }
    execute_command(state, command, command_hash).await
}

async fn execute_command(
    state: &AppState,
    command: ClientCommand,
    command_hash: String,
) -> Responses {
    match command {
        ClientCommand::PrepareContext { meta, request } => {
            // Keep the large context future out of every WebSocket command frame.
            Box::pin(context_session::prepare(state, meta, request)).await
        }
        ClientCommand::ContextLessonPlan { meta, request } => {
            context_session::lesson_plan(state, meta, request).await
        }
        command => execute_service_command(state, command, command_hash).await,
    }
}

async fn execute_service_command(
    state: &AppState,
    command: ClientCommand,
    command_hash: String,
) -> Responses {
    match command {
        ClientCommand::RoomState { meta, request } => {
            native_commands::room(state, meta, request).await
        }
        ClientCommand::OrganCall { meta, request } => {
            native_commands::organ(state, meta, request).await
        }
        ClientCommand::JudgmentRun { meta, request } => {
            native_commands::judgment(state, meta, request).await
        }
        ClientCommand::LifecyclePlan { meta, request } => {
            native_commands::lifecycle(state, meta, request).await
        }
        ClientCommand::PrepareContext { meta, .. }
        | ClientCommand::ContextLessonPlan { meta, .. } => {
            let event = outcome(
                state,
                &meta,
                RECALL_POLICY_COMMAND_REFUSED,
                Some(Failure::new(
                    FailureClass::InputRefused,
                    "recursive_context_command",
                    "context cannot recursively invoke context orchestration",
                )),
            )
            .await;
            Responses {
                direct: vec![serialize(&event)],
                delta: None,
            }
        }
        ClientCommand::PaperBoatReceiptSubscribe { meta } => {
            let receipt_state = state.receipt_tracker.lock().await.state();
            let snapshot = receipt_snapshot(state, Some(&meta), receipt_state);
            Responses {
                direct: vec![serialize(&snapshot)],
                delta: None,
            }
        }
        ClientCommand::Subscribe { meta } | ClientCommand::Resync { meta } => {
            let mut runtime = state.runtime.lock().await;
            if let Err(failure) = refresh_from_room_state(state, &mut runtime) {
                let failed = outcome_with_runtime(
                    state,
                    &meta,
                    RECALL_POLICY_COMMAND_FAILED,
                    Some(failure),
                    &runtime,
                    None,
                );
                return Responses {
                    direct: vec![serialize(&failed)],
                    delta: None,
                };
            }
            let snapshot = snapshot(state, &meta, &runtime);
            Responses {
                direct: vec![serialize(&snapshot)],
                delta: None,
            }
        }
        ClientCommand::Acknowledge {
            meta,
            version,
            sequence,
        } => {
            let runtime = state.runtime.lock().await;
            let (kind, failure) = if version == runtime.cursor.version
                && sequence == runtime.cursor.sequence
            {
                (RECALL_POLICY_COMMAND_ACCEPTED, None)
            } else {
                (
                    RECALL_POLICY_COMMAND_REFUSED,
                    Some(Failure::new(
                        FailureClass::Conflict,
                        "stale_acknowledgement",
                        format!(
                            "stale acknowledgement version/sequence {version}/{sequence}; current is {}/{}",
                            runtime.cursor.version, runtime.cursor.sequence
                        ),
                    )),
                )
            };
            let event = outcome_with_runtime(state, &meta, kind, failure, &runtime, None);
            Responses {
                direct: vec![serialize(&event)],
                delta: None,
            }
        }
        ClientCommand::SetRequestedMode {
            meta,
            base_version,
            requested_mode,
        } => set_requested_mode(state, meta, base_version, requested_mode, command_hash).await,
        ClientCommand::JudgedMode { meta, judged } => {
            let mut runtime = state.runtime.lock().await;
            let mut sessions = runtime.sessions.clone();
            let session = sessions
                .entry(meta.sender_session.clone())
                .or_insert_with(|| RecallPolicySession::fresh(&runtime.projection));
            session.judge_mode(judged.mode);
            let saved = runtime
                .durable
                .finish_pending(&state.room_store)
                .and_then(|()| runtime.durable.save_sessions(&sessions));

            if let Err(message) = saved {
                let failed = outcome_with_runtime(
                    state,
                    &meta,
                    RECALL_POLICY_COMMAND_FAILED,
                    Some(Failure::new(
                        FailureClass::Configuration,
                        "policy_store_failed",
                        message,
                    )),
                    &runtime,
                    None,
                );
                return Responses {
                    direct: vec![serialize(&failed)],
                    delta: None,
                };
            }
            runtime.sessions = sessions;

            // The judgment moves no projection field, so the reply is the
            // standing snapshot: the caller sees the state it is judging for.
            let snapshot = snapshot(state, &meta, &runtime);
            Responses {
                direct: vec![serialize(&snapshot)],
                delta: None,
            }
        }
        ClientCommand::Evaluate { meta, facts } => {
            let mut runtime = state.runtime.lock().await;
            if let Some(response) = idempotency_response(state, &runtime, &meta, &command_hash) {
                return response;
            }
            let requested_mode = runtime.projection.requested_mode;
            let mut sessions = runtime.sessions.clone();
            let session = sessions
                .entry(meta.sender_session.clone())
                .or_insert_with(|| RecallPolicySession::fresh(&runtime.projection));
            let decision = session.evaluate(requested_mode, facts);
            let next = session.projection(timestamp());
            commit_change(
                state,
                &mut runtime,
                &meta,
                command_hash,
                next,
                sessions,
                Some(decision),
            )
        }
        ClientCommand::CompleteRefresh { meta, refresh } => {
            let mut runtime = state.runtime.lock().await;
            if let Some(response) = idempotency_response(state, &runtime, &meta, &command_hash) {
                return response;
            }
            let mut sessions = runtime.sessions.clone();
            let session = sessions
                .entry(meta.sender_session.clone())
                .or_insert_with(|| RecallPolicySession::fresh(&runtime.projection));
            session.complete_refresh(refresh, timestamp());
            let next = session.projection(timestamp());
            commit_change(
                state,
                &mut runtime,
                &meta,
                command_hash,
                next,
                sessions,
                None,
            )
        }
        ClientCommand::FailRefresh { meta, reason } => {
            let mut runtime = state.runtime.lock().await;
            if let Some(response) = idempotency_response(state, &runtime, &meta, &command_hash) {
                return response;
            }
            let mut sessions = runtime.sessions.clone();
            let session = sessions
                .entry(meta.sender_session.clone())
                .or_insert_with(|| RecallPolicySession::fresh(&runtime.projection));
            session.fail_refresh(&reason, timestamp());
            let next = session.projection(timestamp());
            commit_change(
                state,
                &mut runtime,
                &meta,
                command_hash,
                next,
                sessions,
                None,
            )
        }
        ClientCommand::InvalidateAfterCompaction { meta, summary } => {
            let mut context = context_session::session(state, &meta.sender_session).await;
            let mut runtime = state.runtime.lock().await;
            if let Some(response) = idempotency_response(state, &runtime, &meta, &command_hash) {
                return response;
            }
            if let Err(message) =
                context_session::invalidate(state, &meta.sender_session, &mut context)
            {
                let event = outcome_with_runtime(
                    state,
                    &meta,
                    RECALL_POLICY_COMMAND_FAILED,
                    Some(Failure::new(
                        FailureClass::Configuration,
                        "context_cache_failed",
                        message,
                    )),
                    &runtime,
                    None,
                );
                return Responses {
                    direct: vec![serialize(&event)],
                    delta: None,
                };
            }
            let mut sessions = runtime.sessions.clone();
            let session = sessions
                .entry(meta.sender_session.clone())
                .or_insert_with(|| RecallPolicySession::fresh(&runtime.projection));
            session.invalidate_after_compaction(&summary);
            let next = session.projection(timestamp());
            let response = commit_change(
                state,
                &mut runtime,
                &meta,
                command_hash,
                next,
                sessions,
                None,
            );

            if response.delta.is_some() {
                runtime.viewport_sessions.remove(&meta.sender_session);
            }

            response
        }
        ClientCommand::AnalyzeContext { meta, request } => {
            let mut runtime = state.runtime.lock().await;
            let last_nudge_band = runtime
                .viewport_sessions
                .get(&meta.sender_session)
                .map(ViewportSession::last_nudge_band)
                .unwrap_or_default();
            let analysis = match analyze_context(&meta.sender_room, request, last_nudge_band) {
                Ok(analysis) => analysis,
                Err(error) => {
                    let failed = outcome_with_runtime(
                        state,
                        &meta,
                        RECALL_POLICY_COMMAND_FAILED,
                        Some(Failure::new(
                            FailureClass::InputRefused,
                            "invalid_context_request",
                            error.to_string(),
                        )),
                        &runtime,
                        None,
                    );
                    return Responses {
                        direct: vec![serialize(&failed)],
                        delta: None,
                    };
                }
            };
            if let Some(nudge) = &analysis.nudge {
                runtime
                    .viewport_sessions
                    .entry(meta.sender_session.clone())
                    .or_default()
                    .set_last_nudge_band(nudge.band);
            }
            let event = ContextAnalysisEvent {
                meta: event_meta_for_projection(
                    state,
                    Some(&meta),
                    &meta.message_id,
                    &meta.idempotency_key,
                    CONTEXT_ANALYZED,
                    CONTEXT_PROJECTION_ID,
                    runtime.cursor.sequence,
                    body_hash(
                        &serde_json::to_value(&analysis).expect("context analysis serializes"),
                    )
                    .expect("context analysis hashes"),
                    new_id(),
                ),
                analysis,
            };
            Responses {
                direct: vec![serialize(&event)],
                delta: None,
            }
        }
        ClientCommand::ApplyRecallViewport { meta, result, mode } => {
            let mut runtime = state.runtime.lock().await;
            let viewport = apply_viewport(
                result,
                runtime
                    .viewport_sessions
                    .entry(meta.sender_session.clone())
                    .or_default(),
                mode,
            );
            let event = ContextViewportEvent {
                meta: event_meta_for_projection(
                    state,
                    Some(&meta),
                    &meta.message_id,
                    &meta.idempotency_key,
                    CONTEXT_VIEWPORTED,
                    CONTEXT_PROJECTION_ID,
                    runtime.cursor.sequence,
                    body_hash(
                        &serde_json::to_value(&viewport).expect("viewport result serializes"),
                    )
                    .expect("viewport result hashes"),
                    new_id(),
                ),
                result: viewport,
            };
            Responses {
                direct: vec![serialize(&event)],
                delta: None,
            }
        }
        ClientCommand::ProjectHallwayInbox { meta } => project_hallway_inbox(state, meta).await,
        ClientCommand::ClaimHallwayKnock { meta } => claim_hallway_knock(state, meta).await,
        ClientCommand::SettleHallwayKnock { meta, request } => {
            settle_hallway_knock(state, meta, request).await
        }
        ClientCommand::AkashaRecallQuery { meta, payload } => {
            query_akasha_recall(state, meta, payload).await
        }
        ClientCommand::AkashaLessonQuery { meta, payload } => {
            query_akasha_lessons(state, meta, payload).await
        }
        ClientCommand::PresenceOpen { meta, request } => {
            open_presence_frame(state, meta, request).await
        }
        ClientCommand::PresenceCompile { meta, request } => {
            compile_presence_turn(state, meta, request).await
        }
        ClientCommand::PresenceSettle { meta, request } => {
            settle_presence_turn(state, meta, request).await
        }
        ClientCommand::PresenceClose { meta, request } => {
            close_presence_frame(state, meta, request).await
        }
        ClientCommand::RoutingStatus { meta } => {
            routing_response(
                state,
                meta,
                serde_json::to_value(lane_status()).expect("lane status serializes"),
            )
            .await
        }
        ClientCommand::RoutingDispatch { meta, request } => {
            let result = match serde_json::from_value::<DispatchRequest>(request) {
                Ok(request) => {
                    let pages = if request.familiar.trim().is_empty() {
                        Ok(Vec::new())
                    } else {
                        read_spellbook_pages(state).await
                    };
                    let room = state.config.room.as_str();
                    serde_json::to_value(house_dispatch(request, || load_spellbook(room, &pages)))
                        .expect("dispatch receipt serializes")
                }
                Err(error) => invalid_routing_request("routing", error),
            };
            routing_response(state, meta, result).await
        }
        ClientCommand::FamiliarStatus { meta } => {
            let pages = read_spellbook_pages(state).await;
            let result = serde_json::to_value(familiar_status(&state.config.room, &pages))
                .expect("familiar status serializes");
            routing_response(state, meta, result).await
        }
        ClientCommand::SpellbookWrite { meta, request } => {
            let result = write_spellbook_page(state, request).await;
            routing_response(state, meta, result).await
        }
        ClientCommand::NormalizeLineage { meta, request } => {
            let memories = normalize_quest_memories(request);
            lineage_response(state, meta, true, memories).await
        }
        ClientCommand::SettleLineage { meta, lifecycle } => {
            let settled = lifecycle.is_terminal();
            let report = read_quest_report(&lifecycle);
            let memories = normalize_lifecycle_memory(lifecycle, &report)
                .into_iter()
                .collect();
            lineage_response(state, meta, settled, memories).await
        }
        ClientCommand::LogConversation { meta, request } => {
            let result = log_conversation(state, &meta, request).await;
            shell_response(state, meta, result).await
        }
        ClientCommand::PlanTriggerLessons { meta, request } => {
            let plan = process_lesson_plan(request.trigger.as_deref());
            shell_response(state, meta, json!({ "plan": plan })).await
        }
        ClientCommand::BraidTriggerLessons { meta, request } => {
            let reminder = process_lesson_reminder(request.trigger.as_deref(), &request.lessons);
            shell_response(state, meta, json!({ "reminder": reminder })).await
        }
        ClientCommand::ChatSubscribe { meta } => {
            let runtime = state.runtime.lock().await;
            let event = chat_event(
                state,
                Some(&meta),
                CHAT_SNAPSHOT,
                runtime.chat.snapshot(),
                runtime.chat.drafts(),
                runtime.cursor.sequence,
            );
            Responses {
                direct: vec![serialize(&event)],
                delta: None,
            }
        }
        ClientCommand::ChatSay { meta, payload } => {
            let identity = match chat_identity(state, &meta, &payload.room).await {
                Ok(identity) => identity,
                Err(responses) => return *responses,
            };
            let mut runtime = state.runtime.lock().await;
            let appended = runtime.chat.say(
                &identity.operator,
                &payload.text,
                &payload.say_id,
                now_rfc3339(),
            );
            let sequence = runtime.cursor.sequence;
            drop(runtime);
            let appended = match appended {
                Ok(message) => message,
                Err(error) => {
                    let failure =
                        Failure::new(FailureClass::Configuration, "chat_write_failed", error);
                    return chat_refusal(state, &meta, failure).await;
                }
            };
            chat_appended(state, &meta, appended, sequence).await
        }
        ClientCommand::ChatTurn { meta, payload } => {
            let identity = match chat_identity(state, &meta, &payload.room).await {
                Ok(identity) => identity,
                Err(responses) => return *responses,
            };
            let mut runtime = state.runtime.lock().await;
            let appended = runtime.chat.turn(
                &identity.spirit,
                &payload.text,
                &payload.turn_id,
                payload.steps,
                payload.thinking,
                payload.outcome,
                now_rfc3339(),
            );
            let sequence = runtime.cursor.sequence;
            drop(runtime);
            let appended = match appended {
                Ok(message) => message,
                Err(error) => {
                    let failure =
                        Failure::new(FailureClass::Configuration, "chat_write_failed", error);
                    return chat_refusal(state, &meta, failure).await;
                }
            };
            chat_appended(state, &meta, appended, sequence).await
        }
        ClientCommand::ChatDraft { meta, payload } => {
            let identity = match chat_identity(state, &meta, &payload.room).await {
                Ok(identity) => identity,
                Err(responses) => return *responses,
            };
            let mut runtime = state.runtime.lock().await;
            let draft = runtime.chat.draft(
                &identity.spirit,
                &payload.text,
                &payload.turn_id,
                payload.steps,
                payload.thinking,
                now_rfc3339(),
            );
            let sequence = runtime.cursor.sequence;
            drop(runtime);
            let draft = match draft {
                Ok(draft) => draft,
                Err(error) => {
                    let failure =
                        Failure::new(FailureClass::Configuration, "chat_write_failed", error);
                    return chat_refusal(state, &meta, failure).await;
                }
            };
            // A late draft for a settled turn changes nothing and is still
            // accepted: the adapter's report was honest when it left.
            if let Some(draft) = draft {
                let delta = chat_event(
                    state,
                    Some(&meta),
                    CHAT_DELTA,
                    vec![],
                    vec![draft],
                    sequence,
                );
                let _ = state.chat_deltas.send(serialize(&delta));
            }
            chat_appended(state, &meta, None, sequence).await
        }
    }
}

/// The room's authenticated identity, with the claimed room checked against
/// this Host's own room; a foreign room refuses loudly.
async fn chat_identity(
    state: &AppState,
    meta: &CommandMeta,
    claimed_room: &str,
) -> Result<RoomIdentity, Box<Responses>> {
    if claimed_room != state.config.room {
        let failure = Failure::new(
            FailureClass::NotPermitted,
            "foreign_room",
            "chat command names a foreign room",
        );
        return Err(Box::new(chat_refusal(state, meta, failure).await));
    }
    match state.room_store.identity(&state.config.spirit) {
        Ok(identity) => Ok(identity),
        Err(error) => {
            let failure =
                Failure::new(FailureClass::Configuration, "room_state_unavailable", error);
            Err(Box::new(chat_refusal(state, meta, failure).await))
        }
    }
}

/// Answer an append: accepted either way (a duplicate id is a retry), and a
/// fresh line additionally broadcasts one delta to chat subscribers.
async fn chat_appended(
    state: &AppState,
    meta: &CommandMeta,
    appended: Option<ChatMessage>,
    sequence: u64,
) -> Responses {
    if let Some(message) = appended {
        publish_chat(state, Some(meta), message, sequence);
    }
    let outcome_hash = body_hash(&json!({ "ok": true })).expect("chat outcome hashes");
    let event = CommandOutcomeEvent {
        meta: event_meta_for_projection(
            state,
            Some(meta),
            &meta.message_id,
            &meta.idempotency_key,
            CHAT_COMMAND_ACCEPTED,
            CHAT_PROJECTION_ID,
            sequence,
            outcome_hash,
            new_id(),
        ),
        failure: None,
        version: 0,
        state: None,
        decision: None,
    };
    Responses {
        direct: vec![serialize(&event)],
        delta: None,
    }
}

async fn chat_refusal(state: &AppState, meta: &CommandMeta, failure: Failure) -> Responses {
    let runtime = state.runtime.lock().await;
    let failure_hash = body_hash(&json!({ "failure": &failure })).expect("chat refusal hashes");
    let event = CommandOutcomeEvent {
        meta: event_meta_for_projection(
            state,
            Some(meta),
            &meta.message_id,
            &meta.idempotency_key,
            CHAT_COMMAND_REFUSED,
            CHAT_PROJECTION_ID,
            runtime.cursor.sequence,
            failure_hash,
            new_id(),
        ),
        failure: Some(failure),
        version: 0,
        state: None,
        decision: None,
    };
    Responses {
        direct: vec![serialize(&event)],
        delta: None,
    }
}

fn publish_chat(state: &AppState, meta: Option<&CommandMeta>, message: ChatMessage, sequence: u64) {
    let delta = chat_event(state, meta, CHAT_DELTA, vec![message], vec![], sequence);
    let _ = state.chat_deltas.send(serialize(&delta));
}

fn chat_event(
    state: &AppState,
    meta: Option<&CommandMeta>,
    kind: &str,
    messages: Vec<ChatMessage>,
    drafts: Vec<ChatDraft>,
    sequence: u64,
) -> ChatEvent {
    let body_hash = body_hash(&json!({ "messages": messages.len(), "drafts": drafts.len() }))
        .expect("chat frame hashes");
    ChatEvent {
        meta: event_meta_for_projection(
            state,
            meta,
            meta.map_or("", |meta| meta.message_id.as_str()),
            meta.map_or("", |meta| meta.idempotency_key.as_str()),
            kind,
            CHAT_PROJECTION_ID,
            sequence,
            body_hash,
            new_id(),
        ),
        room: state.config.room.clone(),
        messages,
        drafts,
    }
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// The store is the authority for a presence; this process is its cache.
/// A session the store holds live and this process does not is adopted
/// before any door answers, so a Host restart continues the session.
/// Returns the closed row's ledger when the session slept, so a reopen can
/// carry it forward. No pool means memory only, as before.
async fn adopt_presence_from_store(
    state: &AppState,
    runtime: &mut RuntimeState,
    session: &str,
) -> Result<Option<PresenceLedger>, AppError> {
    if runtime.presence.has_session(session) {
        return Ok(None);
    }
    let Some(pool) = state.hallway_pool.as_ref() else {
        return Ok(None);
    };
    let Some(row) = presence_session_load(pool, session).await? else {
        return Ok(None);
    };
    if row.is_live() {
        runtime.presence.adopt(session, row.frame, row.ledger);
        return Ok(None);
    }
    Ok(Some(row.ledger))
}

/// Write the session's frame and ledger as this process holds them. The
/// write is the whole state, so a missed write is repaired by the next.
/// A failed write degrades the point and never fails the door: the door
/// already answered from the same state it tried to persist.
async fn persist_presence(
    state: &AppState,
    runtime: &RuntimeState,
    session: &str,
    binding: &PresenceBinding,
    operation: &'static str,
) -> OutcomeClass {
    let Some(pool) = state.hallway_pool.as_ref() else {
        return OutcomeClass::Ok;
    };
    let Some((frame, ledger)) = runtime.presence.session_state(session) else {
        return OutcomeClass::Ok;
    };
    let written = match presence_session_write_ledger(pool, session, ledger).await {
        Ok(()) => Ok(()),
        // The row is absent or closed under a live process: rewrite it whole.
        Err(AppError::Refusal { .. }) => presence_session_open(pool, binding, frame, ledger)
            .await
            .map(|_| ()),
        Err(error) => Err(error),
    };
    match written {
        Ok(()) => OutcomeClass::Ok,
        Err(error) => {
            eprintln!("presence {operation}: store write failed: {error}");
            OutcomeClass::Degraded
        }
    }
}

fn presence_point(
    state: &AppState,
    operation: &'static str,
    outcome: OutcomeClass,
    error_class: Option<&str>,
) {
    record_point(
        state.insula_binding.as_ref(),
        "host",
        "presence",
        operation,
        outcome,
        error_class,
        None,
    );
}

async fn open_presence_frame(
    state: &AppState,
    meta: CommandMeta,
    request: PresenceOpenRequest,
) -> Responses {
    let mut runtime = state.runtime.lock().await;
    let authentication = match authenticate_presence(state, &meta) {
        Ok(authentication) => authentication,
        Err(failure) => {
            presence_point(
                state,
                "presence_open",
                OutcomeClass::Refused,
                Some("not_authenticated"),
            );
            return presence_refusal_sync(state, &meta, failure, runtime.cursor.sequence);
        }
    };
    let carried = match adopt_presence_from_store(state, &mut runtime, &meta.sender_session).await {
        Ok(carried) => carried,
        Err(error) => {
            presence_point(
                state,
                "presence_open",
                OutcomeClass::Error,
                Some("store_read"),
            );
            let failure = akasha_failure(
                &error,
                "presence_session_load",
                format!("Presence store read failed: {error}"),
            );
            return presence_refusal_sync(state, &meta, failure, runtime.cursor.sequence);
        }
    };
    let binding = authentication.binding.clone();
    let result =
        runtime
            .presence
            .open_carrying(&authentication, &meta.idempotency_key, request, carried);
    let outcome = match &result {
        Ok(_) => persist_presence(state, &runtime, &meta.sender_session, &binding, "open").await,
        Err(_) => OutcomeClass::Refused,
    };
    presence_point(
        state,
        "presence_open",
        outcome,
        result.as_ref().err().map(|_| "refused"),
    );
    presence_response(
        state,
        &meta,
        PRESENCE_OPENED,
        result.map(PresenceResult::Open),
        runtime.cursor.sequence,
    )
}

/// Derive who is present from the authenticated command and the room's own
/// state, and project the capabilities the Host can actually stand behind.
///
/// enough: the open request still carries a binding, but it is a claim. The
/// session comes from the authenticated envelope, the spirit and operator come
/// from room state, and a sender whose spirit disagrees with the room is
/// refused here rather than opening a frame under a name the House does not
/// recognise. Capabilities are never read from the wire.
fn authenticate_presence(
    state: &AppState,
    meta: &CommandMeta,
) -> Result<PresenceAuthentication, Failure> {
    let identity: RoomIdentity =
        state
            .room_store
            .identity(&state.config.spirit)
            .map_err(|message| {
                Failure::new(
                    FailureClass::Configuration,
                    "room_state_unavailable",
                    message,
                )
            })?;
    if identity.room != meta.sender_room {
        return Err(Failure::new(
            FailureClass::NotPermitted,
            "foreign_room",
            format!("Presence sender room {} is not this room", meta.sender_room),
        ));
    }
    if identity.spirit != meta.sender_spirit {
        return Err(Failure::new(
            FailureClass::NotPermitted,
            "foreign_spirit",
            format!(
                "Presence sender spirit {} is not the embodied spirit {}",
                meta.sender_spirit, identity.spirit
            ),
        ));
    }
    Ok(PresenceAuthentication {
        binding: PresenceBinding {
            room: identity.room,
            spirit: identity.spirit,
            operator: identity.operator,
            session: meta.sender_session.clone(),
        },
        capabilities: host_capabilities(
            state.config.database_url.is_some(),
            state.config.nats_url.is_some(),
        ),
    })
}

fn presence_binding_for_live_frame(
    state: &AppState,
    meta: &CommandMeta,
    runtime: &RuntimeState,
) -> Result<PresenceBinding, Failure> {
    let binding = authenticate_presence(state, meta)?.binding;
    if runtime
        .presence
        .session_state(&meta.sender_session)
        .is_some_and(|(frame, _)| frame.binding != binding)
    {
        return Err(Failure::new(
            FailureClass::Conflict,
            "presence_frame_stale",
            "Presence frame identity is stale; close it before opening anew",
        ));
    }
    Ok(binding)
}

async fn compile_presence_turn(
    state: &AppState,
    meta: CommandMeta,
    request: PresenceTurnRequest,
) -> Responses {
    let mut runtime = state.runtime.lock().await;
    if let Err(error) = adopt_presence_from_store(state, &mut runtime, &meta.sender_session).await {
        presence_point(
            state,
            "presence_compile",
            OutcomeClass::Error,
            Some("store_read"),
        );
        let failure = akasha_failure(
            &error,
            "presence_session_load",
            format!("Presence store read failed: {error}"),
        );
        return presence_refusal_sync(state, &meta, failure, runtime.cursor.sequence);
    }
    let binding = match presence_binding_for_live_frame(state, &meta, &runtime) {
        Ok(binding) => binding,
        Err(failure) => {
            return presence_refusal_sync(state, &meta, failure, runtime.cursor.sequence);
        }
    };
    let result = runtime
        .presence
        .compile(&meta.sender_session, &meta.idempotency_key, request);
    let outcome = match &result {
        Ok(_) => persist_presence(state, &runtime, &meta.sender_session, &binding, "compile").await,
        Err(_) => OutcomeClass::Refused,
    };
    presence_point(
        state,
        "presence_compile",
        outcome,
        result.as_ref().err().map(|_| "refused"),
    );
    presence_response(
        state,
        &meta,
        PRESENCE_COMPILED,
        result.map(PresenceResult::Compile),
        runtime.cursor.sequence,
    )
}

async fn settle_presence_turn(
    state: &AppState,
    meta: CommandMeta,
    request: PresenceSettleRequest,
) -> Responses {
    let mut runtime = state.runtime.lock().await;
    let binding = match presence_binding_for_live_frame(state, &meta, &runtime) {
        Ok(binding) => binding,
        Err(failure) => {
            return presence_refusal_sync(state, &meta, failure, runtime.cursor.sequence);
        }
    };
    let result = runtime
        .presence
        .settle(&meta.sender_session, &meta.idempotency_key, request);
    let outcome = match &result {
        Ok(_) => persist_presence(state, &runtime, &meta.sender_session, &binding, "settle").await,
        Err(_) => OutcomeClass::Refused,
    };
    presence_point(
        state,
        "presence_settle",
        outcome,
        result.as_ref().err().map(|_| "refused"),
    );
    presence_response(
        state,
        &meta,
        PRESENCE_SETTLED,
        result.map(PresenceResult::Settle),
        runtime.cursor.sequence,
    )
}

async fn close_presence_frame(
    state: &AppState,
    meta: CommandMeta,
    request: PresenceCloseRequest,
) -> Responses {
    let mut runtime = state.runtime.lock().await;
    if let Err(error) = adopt_presence_from_store(state, &mut runtime, &meta.sender_session).await {
        presence_point(
            state,
            "presence_close",
            OutcomeClass::Error,
            Some("store_read"),
        );
        let failure = akasha_failure(
            &error,
            "presence_session_load",
            format!("Presence store read failed: {error}"),
        );
        return presence_refusal_sync(state, &meta, failure, runtime.cursor.sequence);
    }
    // The ledger leaves memory with the session; read it before the close.
    let ledger = runtime
        .presence
        .session_state(&meta.sender_session)
        .map(|(_, ledger)| ledger.clone());
    let result = runtime
        .presence
        .close(&meta.sender_session, &meta.idempotency_key, request);
    let outcome = match (&result, state.hallway_pool.as_ref(), ledger) {
        (Ok(_), Some(pool), Some(ledger)) => {
            match presence_session_close(pool, &meta.sender_session, &ledger).await {
                Ok(()) => OutcomeClass::Ok,
                Err(error) => {
                    eprintln!("presence close: store write failed: {error}");
                    OutcomeClass::Degraded
                }
            }
        }
        (Ok(_), _, _) => OutcomeClass::Ok,
        (Err(_), _, _) => OutcomeClass::Refused,
    };
    presence_point(
        state,
        "presence_close",
        outcome,
        result.as_ref().err().map(|_| "refused"),
    );
    presence_response(
        state,
        &meta,
        PRESENCE_CLOSED,
        result.map(PresenceResult::Close),
        runtime.cursor.sequence,
    )
}

fn presence_response(
    state: &AppState,
    meta: &CommandMeta,
    event_type: &str,
    result: Result<PresenceResult, PresenceRuntimeError>,
    sequence: u64,
) -> Responses {
    match result {
        Ok(result) => {
            let value = serde_json::to_value(&result).expect("Presence result serializes");
            let event = PresenceResultEvent {
                meta: event_meta_for_projection(
                    state,
                    Some(meta),
                    &meta.message_id,
                    &meta.idempotency_key,
                    event_type,
                    PRESENCE_PROJECTION_ID,
                    sequence,
                    body_hash(&value).expect("Presence result hashes"),
                    new_id(),
                ),
                result,
            };
            Responses {
                direct: vec![serialize(&event)],
                delta: None,
            }
        }
        Err(error) => {
            let message = error.to_string();
            let failure = match error {
                PresenceRuntimeError::MissingFrame => {
                    Failure::new(FailureClass::Conflict, "presence_frame_missing", message)
                }
                PresenceRuntimeError::ReplayOperationConflict { .. }
                | PresenceRuntimeError::ReplayBodyConflict { .. } => {
                    Failure::new(FailureClass::Conflict, "idempotency_key_reused", message)
                }
                PresenceRuntimeError::InactiveContract(_) => Failure::new(
                    FailureClass::Conflict,
                    "presence_contract_inactive",
                    message,
                ),
                // Domain carries summoning's request validation: the caller fixes the call.
                PresenceRuntimeError::Domain(_) => Failure::new(
                    FailureClass::InputRefused,
                    "invalid_presence_request",
                    message,
                ),
            };
            presence_refusal_sync(state, meta, failure, sequence)
        }
    }
}

fn presence_refusal_sync(
    state: &AppState,
    meta: &CommandMeta,
    failure: Failure,
    sequence: u64,
) -> Responses {
    let failure_hash = body_hash(&json!({ "failure": &failure })).expect("Presence refusal hashes");
    let event = CommandOutcomeEvent {
        meta: event_meta_for_projection(
            state,
            Some(meta),
            &meta.message_id,
            &meta.idempotency_key,
            PRESENCE_COMMAND_REFUSED,
            PRESENCE_PROJECTION_ID,
            sequence,
            failure_hash,
            new_id(),
        ),
        failure: Some(failure),
        version: 0,
        state: None,
        decision: None,
    };
    Responses {
        direct: vec![serialize(&event)],
        delta: None,
    }
}

fn hallway_projection_changed(previous: Option<&str>, current: &str, ringing: bool) -> bool {
    previous != Some(current) && (ringing || previous.is_some())
}

fn observe_hallway_projection(
    fingerprints: &mut HashMap<String, String>,
    session: &str,
    fingerprint: &str,
    ringing: bool,
    advance: bool,
) -> bool {
    let changed = hallway_projection_changed(
        fingerprints.get(session).map(String::as_str),
        fingerprint,
        ringing,
    );
    // A queued push is not delivery; offline clients must still see reconciliation.
    if advance {
        fingerprints.insert(session.to_owned(), fingerprint.to_owned());
    }
    changed
}

async fn project_hallway_inbox(state: &AppState, meta: CommandMeta) -> Responses {
    project_hallway_inbox_inner(state, meta, true).await
}

async fn project_hallway_inbox_inner(
    state: &AppState,
    meta: CommandMeta,
    advance: bool,
) -> Responses {
    let _permit = state.hallway_operations.acquire().await;
    let Some(pool) = state.hallway_pool.as_ref() else {
        record_point(
            state.insula_binding.as_ref(),
            "host",
            "host",
            "hallway_projection",
            OutcomeClass::Degraded,
            None,
            None,
        );
        let failed = outcome(
            state,
            &meta,
            RECALL_POLICY_COMMAND_FAILED,
            Some(Failure::new(
                FailureClass::Configuration,
                "database_url_missing",
                "Hallway projection requires DATABASE_URL",
            )),
        )
        .await;
        return Responses {
            direct: vec![serialize(&failed)],
            delta: None,
        };
    };
    let inbox = match hallway_inbox(
        pool,
        HallwayInboxRequest {
            room: meta.sender_room.clone(),
            spirit: meta.sender_spirit.clone(),
            session: meta.sender_session.clone(),
        },
    )
    .await
    {
        Ok(inbox) => inbox,
        Err(error) => {
            record_point(
                state.insula_binding.as_ref(),
                "host",
                "host",
                "hallway_projection",
                app_error_outcome(&error),
                Some("app_error"),
                None,
            );
            let failed = outcome(
                state,
                &meta,
                RECALL_POLICY_COMMAND_FAILED,
                Some(akasha_failure(
                    &error,
                    "hallway_inbox",
                    format!("Hallway projection failed: {error}"),
                )),
            )
            .await;
            return Responses {
                direct: vec![serialize(&failed)],
                delta: None,
            };
        }
    };
    let inbox_value = serde_json::to_value(&inbox).expect("Hallway inbox serializes");
    let fingerprint = body_hash(&inbox_value).expect("Hallway inbox hashes");
    let ringing = inbox
        .hallways
        .iter()
        .any(|entry| entry.unread > 0 || entry.mentions > 0);
    let mut runtime = state.runtime.lock().await;
    if advance {
        runtime
            .hallway_subscriptions
            .entry(meta.sender_session.clone())
            .or_insert((meta.clone(), 0));
    }
    let changed = observe_hallway_projection(
        &mut runtime.hallway_inbox_fingerprints,
        &meta.sender_session,
        &fingerprint,
        ringing,
        advance,
    );
    let event = HallwayInboxProjectionEvent {
        meta: event_meta_for_projection(
            state,
            Some(&meta),
            &meta.message_id,
            &meta.idempotency_key,
            HALLWAY_INBOX_PROJECTED,
            HALLWAY_PROJECTION_ID,
            runtime.cursor.sequence,
            fingerprint,
            new_id(),
        ),
        changed,
        inbox,
    };
    record_point(
        state.insula_binding.as_ref(),
        "host",
        "host",
        "hallway_projection",
        OutcomeClass::Ok,
        None,
        Some((HALLWAY_INBOX_PROJECTED, event.meta.event_id.as_str())),
    );
    Responses {
        direct: vec![serialize(&event)],
        delta: None,
    }
}

/// Host-owned authority gate for Hallway Knock coordination.
///
/// The Host grant and the bound room state gate claims before pool access.
fn knock_spirit(state: &AppState, meta: &CommandMeta) -> Result<String, Failure> {
    let spirit = state
        .room_store
        .embodied_spirit(&state.config.spirit)
        .map_err(|message| {
            Failure::new(
                FailureClass::Configuration,
                "room_state_unavailable",
                message,
            )
        })?;
    knock_authority(&state.config, meta, &spirit)?;
    Ok(spirit)
}

fn knock_authority(config: &HostConfig, meta: &CommandMeta, spirit: &str) -> Result<(), Failure> {
    if !config.knock_autonomy.claims_enabled() {
        return Err(Failure::new(
            FailureClass::NotPermitted,
            "knock_autonomy_disabled",
            "Host Knock autonomy is off; set ATHANOR_HOST_KNOCK_AUTONOMY=claim to enable",
        ));
    }
    if meta.sender_room != config.room || meta.sender_spirit != spirit {
        return Err(Failure::new(
            FailureClass::NotPermitted,
            "foreign_knock_authority",
            "Knock commands must carry this Host's own room and spirit",
        ));
    }
    Ok(())
}

fn app_error_outcome(error: &AppError) -> OutcomeClass {
    match error {
        AppError::Invalid(_) | AppError::Refusal { .. } => OutcomeClass::Refused,
        _ => OutcomeClass::Error,
    }
}

/// An AKASHA error under the Host's own sentence. Its code and class come from
/// the one AKASHA code table in `failure_map`, never from a second copy here.
#[track_caller]
fn akasha_failure(error: &AppError, operation: &str, message: String) -> Failure {
    let mut failure = crate::failure_map::from_error_body(error.protocol_error_body(operation));
    failure.message = message;
    failure.op(operation)
}

/// One honest AKASHA read failure: the failure travels, the ledger does not move.
async fn akasha_failed(state: &AppState, meta: &CommandMeta, failure: Failure) -> Responses {
    let failed = outcome(state, meta, AKASHA_COMMAND_FAILED, Some(failure)).await;
    Responses {
        direct: vec![serialize(&failed)],
        delta: None,
    }
}

/// One read-only AKASHA recall. The room is the bound sender's room, never a
/// payload field, and every retrieval tuning field stays at its substrate
/// default so the GUI reads exactly what the organs read.
async fn query_akasha_recall(
    state: &AppState,
    meta: CommandMeta,
    payload: AkashaRecallQueryPayload,
) -> Responses {
    let Some(pool) = state.hallway_pool.as_ref() else {
        return akasha_failed(
            state,
            &meta,
            Failure::new(
                FailureClass::Configuration,
                "database_url_missing",
                "Akasha recall requires DATABASE_URL",
            ),
        )
        .await;
    };
    let config = match SubstrateConfig::from_env() {
        Ok(config) => config,
        Err(error) => {
            return akasha_failed(
                state,
                &meta,
                akasha_failure(
                    &error,
                    "recall",
                    format!("Akasha recall requires substrate configuration: {error}"),
                ),
            )
            .await;
        }
    };
    let params: RecallParams = serde_json::from_value(json!({
        "room": meta.sender_room,
        "query": payload.query,
        "operator": state.config.operator
    }))
    .expect("recall params carry the bound room, query, and Host operator, every tuning field defaulted");
    let request = match hearth::RecallRequest::try_from(params) {
        Ok(request) => request,
        Err(error) => {
            let failure = Failure::new(
                FailureClass::InputRefused,
                "invalid_params",
                format!("Akasha recall refused: {error}"),
            );
            return akasha_failed(state, &meta, failure).await;
        }
    };
    let result = match recall(pool, &config, request, None).await {
        Ok(result) => serde_json::to_value(&result).expect("Akasha recall result serializes"),
        Err(error) => {
            let failure =
                akasha_failure(&error, "recall", format!("Akasha recall failed: {error}"));
            return akasha_failed(state, &meta, failure).await;
        }
    };
    let runtime = state.runtime.lock().await;
    let event = AkashaRecallResultEvent {
        meta: event_meta_for_projection(
            state,
            Some(&meta),
            &meta.message_id,
            &meta.idempotency_key,
            AKASHA_RECALL_RESULT,
            AKASHA_PROJECTION_ID,
            runtime.cursor.sequence,
            body_hash(&result).expect("Akasha recall result hashes"),
            new_id(),
        ),
        result,
    };
    Responses {
        direct: vec![serialize(&event)],
        delta: None,
    }
}

fn lesson_family(family: AkashaLessonFamily) -> LessonFamily {
    match family {
        AkashaLessonFamily::Coding => LessonFamily::Coding,
        AkashaLessonFamily::Project => LessonFamily::Project,
        AkashaLessonFamily::Writing => LessonFamily::Writing,
        AkashaLessonFamily::Design => LessonFamily::Design,
        AkashaLessonFamily::Audio => LessonFamily::Audio,
    }
}

/// One read-only AKASHA lesson query. Filters arrive bounded from the protocol;
/// the room is binding, so a client can only ever read its own room's scope.
async fn query_akasha_lessons(
    state: &AppState,
    meta: CommandMeta,
    payload: AkashaLessonQueryPayload,
) -> Responses {
    let Some(pool) = state.hallway_pool.as_ref() else {
        return akasha_failed(
            state,
            &meta,
            Failure::new(
                FailureClass::Configuration,
                "database_url_missing",
                "Akasha lesson query requires DATABASE_URL",
            ),
        )
        .await;
    };
    let params = LessonQueryParams {
        room: meta.sender_room.clone(),
        family: lesson_family(payload.family),
        shape: payload.shape,
        project: payload.project,
        register: payload.register,
        stage: payload.stage,
        language_keys: payload.language_keys,
        technology_keys: payload.technology_keys,
        tag: None,
        query: payload.query,
        always_on: false,
        trigger_only: false,
        limit: payload.limit,
        ids: payload.ids,
    };
    let result = match lesson_query(pool, params).await {
        Ok(result) => serde_json::to_value(&result).expect("Akasha lesson result serializes"),
        Err(error) => {
            let failure = akasha_failure(
                &error,
                "lesson_query",
                format!("Akasha lesson query failed: {error}"),
            );
            return akasha_failed(state, &meta, failure).await;
        }
    };
    let runtime = state.runtime.lock().await;
    let event = AkashaLessonResultEvent {
        meta: event_meta_for_projection(
            state,
            Some(&meta),
            &meta.message_id,
            &meta.idempotency_key,
            AKASHA_LESSON_RESULT,
            AKASHA_PROJECTION_ID,
            runtime.cursor.sequence,
            body_hash(&result).expect("Akasha lesson result hashes"),
            new_id(),
        ),
        result,
    };
    Responses {
        direct: vec![serialize(&event)],
        delta: None,
    }
}

async fn claim_hallway_knock(state: &AppState, meta: CommandMeta) -> Responses {
    let mut span = PendingKnockObservation(defer_span(
        state.insula_binding.as_ref(),
        "host",
        "host",
        "knock_claim",
    ));
    let spirit = match knock_spirit(state, &meta) {
        Ok(spirit) => spirit,
        Err(failure) => return knock_gate_failed(state, &meta, span.0.take(), failure).await,
    };
    let Some(pool) = state.hallway_pool.as_ref() else {
        end_span(span.0.take(), OutcomeClass::Degraded, None);
        let failed = outcome(
            state,
            &meta,
            HALLWAY_KNOCK_COMMAND_FAILED,
            Some(Failure::new(
                FailureClass::Configuration,
                "database_url_missing",
                "Hallway Knock claim requires DATABASE_URL",
            )),
        )
        .await;
        return Responses {
            direct: vec![serialize(&failed)],
            delta: None,
        };
    };
    match hallway_knock_claim(
        pool,
        HallwayKnockClaimRequest {
            room: state.config.room.clone(),
            spirit,
            session: meta.sender_session.clone(),
        },
    )
    .await
    {
        Ok(result) => {
            let result_value =
                serde_json::to_value(&result).expect("Hallway Knock claim serializes");
            let mut runtime = state.runtime.lock().await;
            let observation = runtime
                .knock_poll
                .observe(result.knock.is_some(), Instant::now());
            let span = span.0.take();
            match observation {
                KnockPollObservation::ClaimSpan => end_span(span, OutcomeClass::Ok, None),
                KnockPollObservation::PollPoint => record_point(
                    state.insula_binding.as_ref(),
                    "host",
                    "host",
                    "knock_poll",
                    OutcomeClass::Ok,
                    None,
                    None,
                ),
                KnockPollObservation::Quiet => {}
            }
            let event = HallwayKnockClaimedEvent {
                meta: event_meta_for_projection(
                    state,
                    Some(&meta),
                    &meta.message_id,
                    &meta.idempotency_key,
                    HALLWAY_KNOCK_CLAIMED,
                    HALLWAY_PROJECTION_ID,
                    runtime.cursor.sequence,
                    body_hash(&result_value).expect("Hallway Knock claim hashes"),
                    new_id(),
                ),
                result,
            };
            Responses {
                direct: vec![serialize(&event)],
                delta: None,
            }
        }
        Err(error) => {
            end_span(span.0.take(), app_error_outcome(&error), Some("app_error"));
            let (kind, failure) = knock_failure(&error, "hallway_knock_claim", "claim");
            hallway_knock_error(state, &meta, kind, failure).await
        }
    }
}

async fn settle_hallway_knock(
    state: &AppState,
    meta: CommandMeta,
    request: protocol::HallwayKnockSettlePayload,
) -> Responses {
    let span = start_span(
        state.insula_binding.as_ref(),
        "host",
        "host",
        "knock_settle",
    );
    let spirit = match knock_spirit(state, &meta) {
        Ok(spirit) => spirit,
        Err(failure) => return knock_gate_failed(state, &meta, span, failure).await,
    };
    let Some(pool) = state.hallway_pool.as_ref() else {
        end_span(span, OutcomeClass::Degraded, None);
        let failed = outcome(
            state,
            &meta,
            HALLWAY_KNOCK_COMMAND_FAILED,
            Some(Failure::new(
                FailureClass::Configuration,
                "database_url_missing",
                "Hallway Knock settlement requires DATABASE_URL",
            )),
        )
        .await;
        return Responses {
            direct: vec![serialize(&failed)],
            delta: None,
        };
    };
    match hallway_knock_settle(
        pool,
        HallwayKnockSettleRequest {
            room: state.config.room.clone(),
            spirit,
            session: meta.sender_session.clone(),
            knock_id: request.knock_id,
            outcome: request.outcome,
            reason: request.reason,
        },
    )
    .await
    {
        Ok(result) => {
            let result_value =
                serde_json::to_value(&result).expect("Hallway Knock settlement serializes");
            let runtime = state.runtime.lock().await;
            let event = HallwayKnockSettledEvent {
                meta: event_meta_for_projection(
                    state,
                    Some(&meta),
                    &meta.message_id,
                    &meta.idempotency_key,
                    HALLWAY_KNOCK_SETTLED,
                    HALLWAY_PROJECTION_ID,
                    runtime.cursor.sequence,
                    body_hash(&result_value).expect("Hallway Knock settlement hashes"),
                    new_id(),
                ),
                result,
            };
            end_span(span, OutcomeClass::Ok, None);
            Responses {
                direct: vec![serialize(&event)],
                delta: None,
            }
        }
        Err(error) => {
            end_span(span, app_error_outcome(&error), Some("app_error"));
            let (kind, failure) = knock_failure(&error, "hallway_knock_settle", "settlement");
            hallway_knock_error(state, &meta, kind, failure).await
        }
    }
}

/// The Knock gate turned the call away before any pool access: a caller it
/// refuses is refused, a room state it cannot read failed.
async fn knock_gate_failed(
    state: &AppState,
    meta: &CommandMeta,
    span: Option<EmitterSpan>,
    failure: Failure,
) -> Responses {
    let refused = matches!(
        failure.class,
        FailureClass::InputRefused | FailureClass::NotPermitted | FailureClass::Conflict
    );
    let (insula_outcome, kind) = if refused {
        (OutcomeClass::Refused, HALLWAY_KNOCK_COMMAND_REFUSED)
    } else {
        (OutcomeClass::Error, HALLWAY_KNOCK_COMMAND_FAILED)
    };
    end_span(span, insula_outcome, Some("knock_gate"));
    hallway_knock_error(state, meta, kind, failure).await
}

/// AKASHA's Knock answer: a typed refusal is refused under its own code, any
/// other error failed.
#[track_caller]
fn knock_failure(error: &AppError, operation: &str, step: &str) -> (&'static str, Failure) {
    let (kind, message) = match error {
        AppError::Refusal { message, .. } => (
            HALLWAY_KNOCK_COMMAND_REFUSED,
            format!("Hallway Knock {step} refused: {message}"),
        ),
        other => (
            HALLWAY_KNOCK_COMMAND_FAILED,
            format!("Hallway Knock {step} failed: {other}"),
        ),
    };
    (kind, akasha_failure(error, operation, message))
}

async fn hallway_knock_error(
    state: &AppState,
    meta: &CommandMeta,
    kind: &str,
    failure: Failure,
) -> Responses {
    let event = outcome(state, meta, kind, Some(failure)).await;
    Responses {
        direct: vec![serialize(&event)],
        delta: None,
    }
}

async fn routing_response(state: &AppState, meta: CommandMeta, result: Value) -> Responses {
    let runtime = state.runtime.lock().await;
    let event_id = new_id();
    let event = RoutingResultEvent {
        meta: event_meta_for_projection(
            state,
            Some(&meta),
            &meta.message_id,
            &meta.idempotency_key,
            ROUTING_RESULT,
            ROUTING_PROJECTION_ID,
            runtime.cursor.sequence,
            body_hash(&result).expect("routing result hashes"),
            event_id,
        ),
        result,
    };
    Responses {
        direct: vec![serialize(&event)],
        delta: None,
    }
}

async fn lineage_response(
    state: &AppState,
    meta: CommandMeta,
    settled: bool,
    memories: Vec<hearth::lineage::QuestMemory>,
) -> Responses {
    let runtime = state.runtime.lock().await;
    let result = serde_json::to_value(&memories).expect("lineage memories serialize");
    let event = LineageResultEvent {
        meta: event_meta_for_projection(
            state,
            Some(&meta),
            &meta.message_id,
            &meta.idempotency_key,
            LINEAGE_NORMALIZED,
            LINEAGE_PROJECTION_ID,
            runtime.cursor.sequence,
            body_hash(&result).expect("lineage memories hash"),
            new_id(),
        ),
        settled,
        memories,
    };
    Responses {
        direct: vec![serialize(&event)],
        delta: None,
    }
}

async fn shell_response(state: &AppState, meta: CommandMeta, result: Value) -> Responses {
    let runtime = state.runtime.lock().await;
    let event = ShellResultEvent {
        meta: event_meta_for_projection(
            state,
            Some(&meta),
            &meta.message_id,
            &meta.idempotency_key,
            SHELL_RESULT,
            SHELL_PROJECTION_ID,
            runtime.cursor.sequence,
            body_hash(&result).expect("shell result hashes"),
            new_id(),
        ),
        result,
    };
    Responses {
        direct: vec![serialize(&event)],
        delta: None,
    }
}

/// Caller-selected filesystem authority is refused: a supplied `room_dir`
/// must name this Host's configured room directory (canonicalized equal) or
/// stay empty. Anything else is rejected loudly, never silently served.
fn resolve_room_dir<'a>(
    requested: Option<&'a str>,
    config: &'a HostConfig,
) -> Result<Cow<'a, str>, Value> {
    let Some(requested) = requested.filter(|room_dir| !room_dir.trim().is_empty()) else {
        return Ok(config.room_dir.to_string_lossy());
    };

    let supplied = std::path::Path::new(requested.trim());
    let matches_configured = match (supplied.canonicalize(), config.room_dir.canonicalize()) {
        (Ok(supplied), Ok(configured)) => supplied == configured,
        _ => false,
    };
    if matches_configured {
        return Ok(config.room_dir.to_string_lossy());
    }

    Err(json!({
        "ok": false,
        "status": "rejected",
        "errors": [format!(
            "room_dir must name this Host's configured room directory; refused: {requested}"
        )],
        "warnings": [],
        "spawnPacket": Value::Null,
    }))
}

/// Every stored spellbook page, or the reason they could not be read.
/// `routing` owns what the pages mean; the Host only reads the rows.
async fn read_spellbook_pages(state: &AppState) -> Result<Vec<StoredPage>, String> {
    let Some(pool) = state.hallway_pool.as_ref() else {
        return Err(SPELLBOOK_NO_DATABASE.into());
    };
    select_spellbook_pages(pool).await
}

const SPELLBOOK_NO_DATABASE: &str = "this Host has no database";

async fn select_spellbook_pages<'e>(
    executor: impl sqlx::PgExecutor<'e>,
) -> Result<Vec<StoredPage>, String> {
    sqlx::query_as::<_, (String, sqlx::types::Json<Value>)>(
        "SELECT scope, page FROM spellbook_pages ORDER BY scope",
    )
    .fetch_all(executor)
    .await
    .map(|rows| {
        rows.into_iter()
            .map(|(scope, sqlx::types::Json(page))| (scope, page))
            .collect()
    })
    .map_err(|error| error.to_string())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpellbookWriteRequest {
    scope: String,
    page: Value,
}

/// Replace one scope's page whole. The receipt carries this room's familiar
/// status as it stands after the write, or after the refusal.
async fn write_spellbook_page(state: &AppState, request: Value) -> Value {
    let request = match serde_json::from_value::<SpellbookWriteRequest>(request) {
        Ok(request) => request,
        Err(error) => return invalid_routing_request("spellbook write", error),
    };
    let room = state.config.room.as_str();
    let scope = request.scope.trim();
    let outcome = match state.hallway_pool.as_ref() {
        Some(pool) => write_spellbook_transaction(pool, room, scope, &request.page).await,
        None => Err(SPELLBOOK_NO_DATABASE.into()),
    };
    let (errors, pages) = match outcome {
        Ok((errors, pages)) => (errors, Ok(pages)),
        Err(reason) => (
            vec![format!("Spellbook unavailable: {reason}")],
            Err(reason),
        ),
    };
    json!({
        "ok": errors.is_empty(),
        "scope": scope,
        "errors": errors,
        "status": familiar_status(room, &pages),
    })
}

/// One transaction: lock the pages, judge the write against every stored
/// page, upsert, and read the pages back.
async fn write_spellbook_transaction(
    pool: &PgPool,
    room: &str,
    scope: &str,
    page: &Value,
) -> Result<(Vec<String>, Vec<StoredPage>), String> {
    let mut transaction = pool.begin().await.map_err(|error| error.to_string())?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('spellbook-pages', 0))")
        .execute(&mut *transaction)
        .await
        .map_err(|error| error.to_string())?;
    let pages = select_spellbook_pages(&mut *transaction).await?;

    let errors = spellbook_write_errors(room, scope, page, &pages);
    if !errors.is_empty() {
        return Ok((errors, pages));
    }

    sqlx::query(
        "INSERT INTO spellbook_pages (scope, page) VALUES ($1, $2) \
         ON CONFLICT (scope) DO UPDATE SET page = EXCLUDED.page",
    )
    .bind(scope)
    .bind(sqlx::types::Json(page))
    .execute(&mut *transaction)
    .await
    .map_err(|error| error.to_string())?;
    let pages = select_spellbook_pages(&mut *transaction).await?;
    transaction
        .commit()
        .await
        .map_err(|error| error.to_string())?;
    Ok((Vec::new(), pages))
}

fn read_quest_report(lifecycle: &QuestLifecycle) -> String {
    lifecycle
        .report_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default()
}

fn append_line(path: &str, content: &str) -> Result<(), String> {
    if let Some(parent) = std::path::Path::new(path).parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|error| error.to_string())?;
    std::io::Write::write_all(&mut file, content.as_bytes()).map_err(|error| error.to_string())
}

/// Capture the visible conversation: identity, freshness, dedupe marker, and
/// transcript shape all come from `hearth::conversation`. When the request asks
/// for GIGA, its turn jobs are in PostgreSQL before this reply acknowledges them.
async fn log_conversation(
    state: &AppState,
    meta: &CommandMeta,
    mut request: ConversationLogRequest,
) -> Value {
    let config = state.config.as_ref();
    request.room_dir = match resolve_room_dir(Some(&request.room_dir), config) {
        Ok(directory) => directory.into_owned(),
        Err(refusal) => return refusal,
    };
    let now = chrono::Local::now();
    let captured_at = now
        .with_timezone(&chrono::Utc)
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let date_stamp = now.format("%Y-%m-%d").to_string();
    let clock = now.format("%H:%M").to_string();
    let turns: Vec<ConversationTurn> = conversation_turns(&request.messages, &captured_at);
    let fresh = is_fresh_conversation(&turns);
    let ledger_directory = source_ledger_directory(&request.room_dir);

    let mut appended = 0_u64;
    let mut skipped = 0_u64;
    let mut errors = Vec::new();
    let mut logged = Vec::new();
    let mut ledger_failures = 0_usize;

    if request.persist {
        let transcript_lock = match crate::organ::orihon::transcripts::migrate_and_lock(
            std::path::Path::new(&request.room_dir),
        ) {
            Ok(lock) => Some(lock),
            Err(error) => {
                errors.push(json!({"surface": "transcript", "error": error}));
                None
            }
        };
        let transcript = transcript_path(&request.room_dir, &date_stamp);
        let ledger = source_ledger_path(&request.room_dir, &date_stamp);
        let mut existing_transcript = if transcript_lock.is_some() {
            std::fs::read_to_string(&transcript).unwrap_or_default()
        } else {
            String::new()
        };
        let mut existing_ledger = std::fs::read_to_string(&ledger).unwrap_or_default();
        for turn in &turns {
            let key = turn_key(&request.session_id, turn);
            if transcript_lock.is_some() {
                let marker = turn_marker(&key);
                let label = turn_label(&turn.role, &request.operator, &request.spirit);
                match transcript_entry(
                    &existing_transcript,
                    &marker,
                    &date_stamp,
                    &clock,
                    label,
                    &turn.text,
                ) {
                    Some(entry) => match append_line(&transcript, &entry) {
                        Ok(()) => {
                            existing_transcript.push_str(&entry);
                            appended += 1;
                        }
                        Err(error) => errors.push(json!({
                            "key": key,
                            "surface": "transcript",
                            "error": error,
                        })),
                    },
                    None => skipped += 1,
                }
            }

            let source = logged_turn(turn, &request.session_id);
            let ledger_ready = match source_ledger_entry(&existing_ledger, &source) {
                Ok(Some(entry)) => match append_line(&ledger, &entry) {
                    Ok(()) => {
                        existing_ledger.push_str(&entry);
                        true
                    }
                    Err(error) => {
                        errors.push(json!({
                            "key": key,
                            "surface": "giga_source_ledger",
                            "error": error,
                        }));
                        false
                    }
                },
                Ok(None) => true,
                Err(error) => {
                    errors.push(json!({
                        "key": key,
                        "surface": "giga_source_ledger",
                        "error": error,
                    }));
                    false
                }
            };
            if ledger_ready {
                logged.push(source);
            } else {
                ledger_failures += 1;
            }
        }
    }

    let giga = match request.giga.as_ref() {
        Some(capture) => {
            crate::organ::capture_giga(
                config,
                state.hallway_pool.as_ref(),
                &state.giga,
                capture,
                request.persist,
                &logged,
                ledger_failures,
            )
            .await
        }
        None => Value::Null,
    };

    if request.persist {
        // Turn identities and job counts only: no text, no event list.
        let debug = json!({
            "timestamp": captured_at,
            "room": &meta.sender_room,
            "source": &request.source,
            "turns": turns.len(),
            "appended": appended,
            "skipped": skipped,
            "errors": errors.clone(),
            "sourceLedgerDirectory": &ledger_directory,
            "giga": giga.as_object().map(|receipt| json!({
                "status": receipt.get("status"),
                "reason": receipt.get("reason"),
                "acceptedTurns": receipt.get("acceptedTurns"),
                "duplicateTurns": receipt.get("duplicateTurns"),
                "errors": receipt.get("errors"),
            })),
        });
        // Debug provenance must never block capture.
        let _ = append_line(
            &transcript_debug_path(&request.room_dir),
            &format!("{debug}\n"),
        );
    }

    json!({
        "turns": turns.len(),
        "fresh": fresh,
        "appended": appended,
        "skipped": skipped,
        "errors": errors,
        "sourceLedgerDirectory": ledger_directory,
        "giga": giga,
    })
}

fn invalid_routing_request(kind: &str, error: serde_json::Error) -> Value {
    json!({
        "ok": false,
        "status": "rejected",
        "errors": [format!("Invalid {kind} request: {error}")],
        "warnings": [],
        "spawnPacket": Value::Null,
    })
}

async fn set_requested_mode(
    state: &AppState,
    meta: CommandMeta,
    base_version: u64,
    requested_mode: protocol::RecallRequestedMode,
    command_hash: String,
) -> Responses {
    let mut runtime = state.runtime.lock().await;
    if let Some(response) = idempotency_response(state, &runtime, &meta, &command_hash) {
        return response;
    }
    if let Err(failure) = refresh_from_room_state(state, &mut runtime) {
        let failed = outcome_with_runtime(
            state,
            &meta,
            RECALL_POLICY_COMMAND_FAILED,
            Some(failure),
            &runtime,
            None,
        );
        return Responses {
            direct: vec![serialize(&failed)],
            delta: None,
        };
    }
    if base_version != runtime.cursor.version {
        let refusal = outcome_with_runtime(
            state,
            &meta,
            RECALL_POLICY_COMMAND_REFUSED,
            Some(Failure::new(
                FailureClass::Conflict,
                "stale_base_version",
                format!(
                    "stale base_version {base_version}; current version is {}",
                    runtime.cursor.version
                ),
            )),
            &runtime,
            None,
        );
        if let Err(error) = runtime.durable.save_receipt(DurableReceipt {
            idempotency_key: meta.idempotency_key.clone(),
            body_hash: command_hash,
            outcome: refusal.clone(),
            stored_at: timestamp(),
        }) {
            tracing::warn!(%error, "Recall policy refusal receipt was not persisted");
        }
        return Responses {
            direct: vec![serialize(&refusal)],
            delta: None,
        };
    }
    let next = apply_requested_mode(&runtime.projection, requested_mode, timestamp());
    let sessions = runtime.sessions.clone();
    commit_change(
        state,
        &mut runtime,
        &meta,
        command_hash,
        next,
        sessions,
        None,
    )
}

fn refresh_from_room_state(state: &AppState, runtime: &mut RuntimeState) -> Result<(), Failure> {
    runtime
        .durable
        .finish_pending(&state.room_store)
        .map_err(|message| {
            Failure::new(FailureClass::Configuration, "policy_store_failed", message)
        })?;
    let projection = state.room_store.load().map_err(|message| {
        Failure::new(
            FailureClass::Configuration,
            "room_state_unavailable",
            message,
        )
    })?;
    let hash = state_hash(&projection).map_err(|message| {
        Failure::new(FailureClass::Internal, "projection_cursor_failed", message)
    })?;

    if hash == runtime.cursor.state_hash {
        return Ok(());
    }

    let cursor = runtime.cursor.advance(hash).map_err(|message| {
        Failure::new(FailureClass::Internal, "projection_cursor_failed", message)
    })?;
    let sessions = HashMap::from([(
        state.config.session.clone(),
        RecallPolicySession::fresh(&projection),
    )]);
    let checkpoint = runtime
        .durable
        .commit_policy(
            &state.room_store,
            PolicyCheckpoint {
                projection,
                cursor,
                sessions,
            },
            None,
        )
        .map_err(|message| {
            Failure::new(FailureClass::Configuration, "policy_store_failed", message)
        })?;
    runtime.projection = checkpoint.projection;
    runtime.cursor = checkpoint.cursor;
    runtime.sessions = checkpoint.sessions;

    Ok(())
}

fn idempotency_response(
    state: &AppState,
    runtime: &RuntimeState,
    meta: &CommandMeta,
    command_hash: &str,
) -> Option<Responses> {
    let receipt = runtime.durable.receipt(&meta.idempotency_key)?;
    if receipt.body_hash == command_hash {
        return Some(Responses {
            direct: vec![serialize(&receipt.outcome)],
            delta: None,
        });
    }
    let refusal = outcome_with_runtime(
        state,
        meta,
        RECALL_POLICY_COMMAND_REFUSED,
        Some(Failure::new(
            FailureClass::Conflict,
            "idempotency_key_reused",
            "idempotency_key was already used for a different command body",
        )),
        runtime,
        None,
    );
    Some(Responses {
        direct: vec![serialize(&refusal)],
        delta: None,
    })
}

fn commit_change(
    state: &AppState,
    runtime: &mut RuntimeState,
    meta: &CommandMeta,
    command_hash: String,
    next: RecallPolicyState,
    sessions: HashMap<String, RecallPolicySession>,
    decision: Option<RecallPolicyDecision>,
) -> Responses {
    let has_decision = decision.is_some();
    let mutations = RecallPolicyMutation::between(&runtime.projection, &next);
    let base_version = runtime.cursor.version;
    let cursor = match state_hash(&next).and_then(|hash| runtime.cursor.advance(hash)) {
        Ok(cursor) => cursor,
        Err(message) => {
            let failed = outcome_with_runtime(
                state,
                meta,
                RECALL_POLICY_COMMAND_FAILED,
                Some(Failure::new(
                    FailureClass::Internal,
                    "projection_cursor_failed",
                    message,
                )),
                runtime,
                None,
            );

            return Responses {
                direct: vec![serialize(&failed)],
                delta: None,
            };
        }
    };
    let next_version = cursor.version;
    let next_sequence = cursor.sequence;
    let next_hash = cursor.state_hash.clone();
    let accepted = CommandOutcomeEvent {
        meta: event_meta(
            state,
            Some(meta),
            &meta.message_id,
            &meta.idempotency_key,
            RECALL_POLICY_COMMAND_ACCEPTED,
            next_sequence,
            next_hash.clone(),
            new_id(),
        ),
        failure: None,
        version: next_version,
        state: Some(next.clone()),
        decision,
    };
    let committed = runtime.durable.commit_policy(
        &state.room_store,
        PolicyCheckpoint {
            projection: next,
            cursor,
            sessions,
        },
        Some(DurableReceipt {
            idempotency_key: meta.idempotency_key.clone(),
            body_hash: command_hash,
            outcome: accepted.clone(),
            stored_at: timestamp(),
        }),
    );
    let checkpoint = match committed {
        Ok(checkpoint) => checkpoint,
        Err(message) => {
            let failed = outcome_with_runtime(
                state,
                meta,
                RECALL_POLICY_COMMAND_FAILED,
                Some(Failure::new(
                    FailureClass::Configuration,
                    "policy_store_failed",
                    message,
                )),
                runtime,
                None,
            );

            return Responses {
                direct: vec![serialize(&failed)],
                delta: None,
            };
        }
    };
    runtime.projection = checkpoint.projection;
    runtime.cursor = checkpoint.cursor;
    runtime.sessions = checkpoint.sessions;

    if has_decision {
        record_point(
            state.insula_binding.as_ref(),
            "host",
            "host",
            "recall_policy_decide",
            OutcomeClass::Ok,
            None,
            Some((
                RECALL_POLICY_COMMAND_ACCEPTED,
                accepted.meta.event_id.as_str(),
            )),
        );
    }
    let delta_event_id = new_id();
    let delta = DeltaEvent {
        meta: event_meta(
            state,
            Some(meta),
            &meta.message_id,
            &meta.idempotency_key,
            RECALL_POLICY_DELTA,
            next_sequence,
            next_hash,
            delta_event_id.clone(),
        ),
        delta_id: delta_event_id,
        base_version,
        next_version,
        source_event_ids: vec![accepted.meta.event_id.clone()],
        mutations,
        coalesce_key: "recall_policy".into(),
    };
    Responses {
        direct: vec![serialize(&accepted)],
        delta: Some(serialize(&delta)),
    }
}

fn validate_command(state: &AppState, command: &ClientCommand) -> Result<(), Failure> {
    let meta = command.meta();
    if meta.max_hops != 1 {
        return Err(Failure::new(
            FailureClass::InputRefused,
            "invalid_max_hops",
            "max_hops must be exactly 1",
        ));
    }
    if meta.correlation_id != meta.message_id {
        return Err(Failure::new(
            FailureClass::InputRefused,
            "invalid_correlation_id",
            "correlation_id must equal message_id for a client command",
        ));
    }
    let Ok(expires) = chrono::DateTime::parse_from_rfc3339(&meta.expires_at) else {
        return Err(Failure::new(
            FailureClass::InputRefused,
            "invalid_expires_at",
            "expires_at must be an RFC 3339 timestamp",
        ));
    };
    if expires <= chrono::Utc::now() {
        return Err(Failure::new(
            FailureClass::Deadline,
            "command_expired",
            "command has expired",
        ));
    }
    let expected = &state.config;
    let blank_binding = meta.house_id.is_empty()
        && meta.sender_room.is_empty()
        && meta.sender_spirit.is_empty()
        && meta.sender_session.is_empty()
        && meta.recipient.is_empty()
        && meta.reply_target.is_empty()
        && meta.scope.is_empty()
        && meta.visibility.is_empty()
        && meta.authority_class.is_empty();
    if matches!(
        command,
        ClientCommand::Subscribe { .. } | ClientCommand::PaperBoatReceiptSubscribe { .. }
    ) && blank_binding
    {
        return Ok(());
    }
    let spirit = state
        .room_store
        .embodied_spirit(&expected.spirit)
        .map_err(|message| {
            Failure::new(
                FailureClass::Configuration,
                "room_state_unavailable",
                message,
            )
        })?;
    if meta.house_id != expected.house_id
        || meta.sender_room != expected.room
        || meta.sender_spirit != spirit
        || meta.sender_session.trim().is_empty()
        || meta.sender_session.len() > 256
        || meta.recipient != HOST_RECIPIENT
        || meta.reply_target != meta.sender_session
        || meta.scope != expected.scope()
        || meta.visibility != "operator"
        || meta.authority_class != "room_state"
    {
        return Err(Failure::new(
            FailureClass::NotPermitted,
            "foreign_binding",
            "command binding is foreign or does not match the authenticated Host binding",
        ));
    }
    Ok(())
}

fn snapshot(state: &AppState, meta: &CommandMeta, runtime: &RuntimeState) -> SnapshotEvent {
    let snapshot_id = new_id();
    SnapshotEvent {
        meta: event_meta(
            state,
            Some(meta),
            &meta.message_id,
            &meta.idempotency_key,
            RECALL_POLICY_SNAPSHOT,
            runtime.cursor.sequence,
            runtime.cursor.state_hash.clone(),
            new_id(),
        ),
        snapshot_id,
        version: runtime.cursor.version,
        state: runtime.projection.clone(),
    }
}

async fn outcome(
    state: &AppState,
    meta: &CommandMeta,
    kind: &str,
    failure: Option<Failure>,
) -> CommandOutcomeEvent {
    let runtime = state.runtime.lock().await;
    outcome_with_runtime(state, meta, kind, failure, &runtime, None)
}

/// The refusal of a command, under the projection that owns its type. A
/// recall_policy refusal carries the policy state, as every recall_policy
/// outcome does; any other refusal carries the failure alone, as a chat or
/// Presence refusal does. `None` refuses a frame that no projection owns.
async fn command_refusal(
    state: &AppState,
    command: Option<&CommandMeta>,
    message_id: &str,
    idempotency_key: &str,
    projection: Option<&str>,
    failure: Failure,
) -> CommandOutcomeEvent {
    let fallback_id = new_id();
    let message_id = if message_id.trim().is_empty() {
        fallback_id.as_str()
    } else {
        message_id
    };
    let idempotency_key = if idempotency_key.trim().is_empty() {
        message_id
    } else {
        idempotency_key
    };
    let runtime = state.runtime.lock().await;

    if projection == Some(RECALL_POLICY_PROJECTION_ID) {
        return CommandOutcomeEvent {
            meta: event_meta(
                state,
                command,
                message_id,
                idempotency_key,
                RECALL_POLICY_COMMAND_REFUSED,
                runtime.cursor.sequence,
                runtime.cursor.state_hash.clone(),
                new_id(),
            ),
            failure: Some(failure),
            version: runtime.cursor.version,
            state: Some(runtime.projection.clone()),
            decision: None,
        };
    }

    let kind = match projection {
        Some(projection) => format!("athanor.{projection}.command_refused"),
        None => COMMAND_REFUSED.to_owned(),
    };
    let failure_hash = body_hash(&json!({ "failure": &failure })).expect("a refusal hashes");
    CommandOutcomeEvent {
        meta: event_meta_for_projection(
            state,
            command,
            message_id,
            idempotency_key,
            &kind,
            projection.unwrap_or_default(),
            runtime.cursor.sequence,
            failure_hash,
            new_id(),
        ),
        failure: Some(failure),
        version: 0,
        state: None,
        decision: None,
    }
}

fn outcome_with_runtime(
    state: &AppState,
    meta: &CommandMeta,
    kind: &str,
    failure: Option<Failure>,
    runtime: &RuntimeState,
    decision: Option<RecallPolicyDecision>,
) -> CommandOutcomeEvent {
    CommandOutcomeEvent {
        meta: event_meta(
            state,
            Some(meta),
            &meta.message_id,
            &meta.idempotency_key,
            kind,
            runtime.cursor.sequence,
            runtime.cursor.state_hash.clone(),
            new_id(),
        ),
        failure,
        version: runtime.cursor.version,
        state: Some(runtime.projection.clone()),
        decision,
    }
}

async fn diagnostic_refusal(
    state: &AppState,
    projection: Option<&str>,
    failure: Failure,
) -> String {
    let event = command_refusal(
        state,
        None,
        "unparsed-command",
        "unparsed-command",
        projection,
        failure,
    )
    .await;
    serialize(&event)
}

fn event_meta(
    state: &AppState,
    command: Option<&CommandMeta>,
    correlation_id: &str,
    idempotency_key: &str,
    kind: &str,
    sequence: u64,
    state_hash: String,
    event_id: String,
) -> EventMeta {
    event_meta_for_projection(
        state,
        command,
        correlation_id,
        idempotency_key,
        kind,
        RECALL_POLICY_PROJECTION_ID,
        sequence,
        state_hash,
        event_id,
    )
}

fn event_meta_for_projection(
    state: &AppState,
    command: Option<&CommandMeta>,
    correlation_id: &str,
    idempotency_key: &str,
    kind: &str,
    projection_id: &str,
    sequence: u64,
    state_hash: String,
    event_id: String,
) -> EventMeta {
    let sender_session = command
        .map(|meta| meta.sender_session.trim())
        .filter(|session| !session.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| state.config.session.clone());
    EventMeta {
        schema_version: HOST_SCHEMA_VERSION,
        event_id,
        house_id: state.config.house_id.clone(),
        sender_room: state.config.room.clone(),
        sender_spirit: state.config.spirit.clone(),
        sender_session: sender_session.clone(),
        recipient: sender_session,
        command_or_event_type: kind.into(),
        correlation_id: correlation_id.into(),
        causation_id: correlation_id.into(),
        reply_target: HOST_RECIPIENT.to_owned(),
        idempotency_key: idempotency_key.into(),
        source_record_refs: Vec::new(),
        scope: state.config.scope(),
        visibility: "operator".into(),
        authority_class: "room_state".into(),
        created_at: timestamp(),
        projection_id: projection_id.into(),
        sequence,
        state_hash,
    }
}

fn receipt_snapshot(
    state: &AppState,
    command: Option<&CommandMeta>,
    receipt_state: PaperBoatReceiptState,
) -> PaperBoatReceiptEvent {
    let receipt = receipt_state.receipt.as_ref();
    let sequence = receipt
        .map(|value| value.original_stream_sequence)
        .unwrap_or(0);
    let event_id = receipt
        .map(|value| value.event_id.clone())
        .unwrap_or_else(new_id);
    let correlation_id = command
        .map(|meta| meta.message_id.clone())
        .unwrap_or_else(|| event_id.clone());
    let idempotency_key = receipt
        .map(|value| value.event_id.clone())
        .or_else(|| command.map(|meta| meta.idempotency_key.clone()))
        .unwrap_or_else(|| event_id.clone());
    let state_hash = hex::encode(Sha256::digest(
        serde_json::to_vec(&receipt_state)
            .expect("typed receipt state contains no fallible JSON values"),
    ));
    PaperBoatReceiptEvent {
        meta: EventMeta {
            schema_version: HOST_SCHEMA_VERSION,
            event_id,
            house_id: state.config.house_id.clone(),
            sender_room: state.config.room.clone(),
            sender_spirit: state.config.spirit.clone(),
            sender_session: state.config.session.clone(),
            recipient: state.config.session.clone(),
            command_or_event_type: PAPER_BOAT_RECEIPT_SNAPSHOT.into(),
            correlation_id: correlation_id.clone(),
            causation_id: correlation_id,
            reply_target: HOST_RECIPIENT.to_owned(),
            idempotency_key,
            source_record_refs: Vec::new(),
            scope: format!("room:{}:paper_boat_receipt", state.config.room),
            visibility: "operator".into(),
            authority_class: "delivery_receipt".into(),
            created_at: receipt
                .map(|value| value.processed_at.clone())
                .unwrap_or_else(timestamp),
            projection_id: PAPER_BOAT_RECEIPT_PROJECTION_ID.into(),
            sequence,
            state_hash,
        },
        snapshot_id: new_id(),
        state: receipt_state,
    }
}

/// How long an ephemeral receipt replay consumer may sit idle before JetStream
/// reaps it. Its own knob, not the ack window it currently equals: this one is
/// "how long after the socket goes quiet do we stop paying for the cursor",
/// which is a client-liveness question, and it is free to move without touching
/// how long a delivered receipt has to be acknowledged.
const RECEIPT_CONSUMER_IDLE_TTL: std::time::Duration = std::time::Duration::from_secs(30);
/// How long the server may hold one receipt pull before answering it empty,
/// and how much longer the client waits before deciding the server is gone.
const RECEIPT_BATCH_EXPIRES: std::time::Duration = std::time::Duration::from_secs(5);
const RECEIPT_BATCH_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

fn hallway_sea_failure(state: &AppState, operation: &'static str, reason: &str) {
    record_point(
        state.insula_binding.as_ref(),
        "host",
        "origami",
        operation,
        OutcomeClass::Error,
        Some(reason),
        None,
    );
}

async fn run_hallway_bridge(state: AppState) {
    let Some(url) = state.config.nats_url.as_deref() else {
        hallway_sea_failure(&state, "hallway.consume", "nats_not_configured");
        return;
    };
    let mut last_failure = None;
    let mut retry = 0usize;
    loop {
        let result = tokio::select! {
            _ = state.cancellation.cancelled() => return,
            result = consume_hallway(&state, url) => result,
        };
        if let Err(reason) = result {
            if last_failure != Some(reason) {
                hallway_sea_failure(&state, "hallway.consume", reason);
                last_failure = Some(reason);
            }
        }
        let backoff = origami::cranes::broker::CONSUMER_BACKOFF;
        tokio::select! {
            _ = state.cancellation.cancelled() => return,
            _ = tokio::time::sleep(backoff[retry.min(backoff.len() - 1)]) => {}
        }
        retry = retry.saturating_add(1);
    }
}

async fn consume_hallway(state: &AppState, url: &str) -> Result<(), &'static str> {
    use origami::cranes::broker::Broker;
    let client = origami::cranes::broker::connect_options(state.config.nats_auth.as_ref())
        .connection_timeout(Duration::from_secs(1))
        .connect(url)
        .await
        .map_err(|_| "connect_failed")?;
    let context = async_nats::jetstream::new(client);
    let consumer = Broker::hallway_consumer(&context, &state.config.room)
        .await
        .map_err(|_| "consumer_configuration_failed")?;
    loop {
        let mut messages = consumer
            .fetch()
            .max_messages(1)
            .expires(MAX_EXPIRES)
            .messages()
            .await
            .map_err(|_| "pull_failed")?;
        while let Some(message) = messages.next().await {
            let message = message.map_err(|_| "receive_failed")?;
            consume_hallway_message(state, message).await?;
        }
    }
}

async fn consume_hallway_message(
    state: &AppState,
    message: async_nats::jetstream::Message,
) -> Result<(), &'static str> {
    use origami::hallways::sea::{HallwayPostProjection, hallway_room_subject};
    let projection = serde_json::from_slice::<HallwayPostProjection>(&message.payload);
    let valid = projection.as_ref().is_ok_and(|projection| {
        projection.schema_version == 1
            && projection.message_id > 0
            && projection.sequence > 0
            && message.subject.as_str() == hallway_room_subject(&state.config.room)
            && projection.from_room != state.config.room
            && (projection.to_rooms.is_empty() || projection.to_rooms.contains(&state.config.room))
    });
    if !valid {
        // Insula retains the poison reason, never the untrusted payload.
        hallway_sea_failure(state, "hallway.dead_letter", "invalid_projection");
        message
            .ack_with(async_nats::jetstream::message::AckKind::Term)
            .await
            .map_err(|_| "term_failed")?;
        return Ok(());
    }
    let sessions: Vec<_> = {
        let runtime = state.runtime.lock().await;
        runtime
            .hallway_inbox_fingerprints
            .keys()
            .filter_map(|session| runtime.hallway_subscriptions.get(session))
            .filter(|(_, count)| *count > 0)
            .map(|(meta, _)| meta.clone())
            .collect()
    };
    let push = async {
        let mut projections = futures_util::stream::iter(sessions)
            .map(|meta| async move {
                let session = meta.sender_session.clone();
                let responses = match tokio::time::timeout(
                    ACK_WAIT,
                    project_hallway_inbox_inner(state, meta, false),
                )
                .await
                {
                    Ok(responses) => responses,
                    Err(_) => {
                        hallway_sea_failure(state, "hallway.push", "projection_timeout");
                        return;
                    }
                };
                for response in responses.direct {
                    let _ = state.hallway_deltas.send((session.clone(), response));
                }
            })
            .buffer_unordered(4);
        while projections.next().await.is_some() {}
    };
    tokio::pin!(push);
    // AckWait is a lease; renew while bounded database/push attempts are in flight.
    let mut lease = tokio::time::interval(ACK_WAIT / 2);
    loop {
        tokio::select! {
            _ = &mut push => break,
            _ = lease.tick() => {
                message.ack_with(async_nats::jetstream::message::AckKind::Progress).await
                    .map_err(|_| "lease_failed")?;
            }
        }
    }
    message.ack().await.map_err(|_| "ack_failed")
}

async fn run_receipt_bridge(state: AppState, nats_url: String) {
    loop {
        if state.cancellation.is_cancelled() {
            return;
        }
        state.receipt_tracker.lock().await.connecting();
        // Retired connection callbacks must never overwrite a newer bridge's health.
        let connection_lost = CancellationToken::new();
        let callback_connection = connection_lost.clone();
        let connecting = origami::cranes::broker::connect_options(state.config.nats_auth.as_ref())
            .event_callback(move |event| {
                let connection_lost = callback_connection.clone();
                async move {
                    if matches!(
                        event,
                        async_nats::Event::Disconnected | async_nats::Event::Closed
                    ) {
                        connection_lost.cancel();
                    }
                }
            })
            .connect(&nats_url);
        let connected = tokio::select! {
            _ = state.cancellation.cancelled() => return,
            connected = connecting => connected,
        };
        let client = match connected {
            Ok(client) => client,
            Err(_) => {
                publish_receipt_degradation(&state, "AKASHA delivery broker is unavailable").await;
                if wait_receipt_retry(&state).await {
                    return;
                }
                continue;
            }
        };
        let context = async_nats::jetstream::new(client);
        let found = tokio::select! {
            _ = state.cancellation.cancelled() => return,
            found = context.get_stream(RECEIPT_STREAM_NAME) => found,
        };
        let stream = match found {
            Ok(stream) => stream,
            Err(_) => {
                publish_receipt_degradation(
                    &state,
                    "AKASHA delivery receipt stream is not configured yet",
                )
                .await;
                if wait_receipt_retry(&state).await {
                    return;
                }
                continue;
            }
        };
        let config = async_nats::jetstream::consumer::pull::Config {
            name: Some(format!("athanor-host-receipts-{}", Uuid::new_v4().simple())),
            description: Some(
                "Bounded ephemeral Host replay of sanitized Paper Boat receipts".into(),
            ),
            deliver_policy: async_nats::jetstream::consumer::DeliverPolicy::All,
            ack_policy: async_nats::jetstream::consumer::AckPolicy::Explicit,
            ack_wait: ACK_WAIT,
            max_deliver: MAX_DELIVER,
            filter_subject: RECEIPT_SUBJECT.into(),
            max_ack_pending: MAX_ACK_PENDING,
            max_batch: MAX_BATCH,
            max_expires: MAX_EXPIRES,
            // The seam: this is a genuinely different consumer on the same
            // stream as origami's cranes broker, not a drifted copy of it.
            // The broker's lane consumers are durable ledger writers whose
            // cursor must outlive a restart; this one is ephemeral -- named
            // per connection, discarded after inactive_threshold, and read
            // only to refill one live socket. A cursor nobody will resume
            // has no reason to touch disk, so storage is memory and the
            // consumer is allowed to disappear with the client. That is why
            // memory_storage disagrees with broker's `false`, and why this
            // config carries no durable_name and no CONSUMER_BACKOFF: a
            // ten-minute backoff would outlive the socket it serves.
            inactive_threshold: RECEIPT_CONSUMER_IDLE_TTL,
            num_replicas: NUM_REPLICAS,
            memory_storage: true,
            ..Default::default()
        };
        let created = tokio::select! {
            _ = state.cancellation.cancelled() => return,
            created = stream.create_consumer(config) => created,
        };
        let mut consumer = match created {
            Ok(consumer) => consumer,
            Err(_) => {
                publish_receipt_degradation(
                    &state,
                    "AKASHA delivery receipt replay consumer is unavailable",
                )
                .await;
                if wait_receipt_retry(&state).await {
                    return;
                }
                continue;
            }
        };
        let receipt_state = {
            let mut tracker = state.receipt_tracker.lock().await;
            tracker.connected();
            tracker.state()
        };
        let event = receipt_snapshot(&state, None, receipt_state);
        let _ = state.receipts.send(serialize(&event));
        'replay: loop {
            let batch = consumer
                .fetch()
                .max_messages(64)
                .expires(RECEIPT_BATCH_EXPIRES);
            let fetched = tokio::select! {
                _ = state.cancellation.cancelled() => return,
                _ = connection_lost.cancelled() => {
                    publish_receipt_degradation(&state, "AKASHA delivery broker connection was lost").await;
                    break 'replay;
                }
                result = batch.messages() => result,
            };
            let mut messages = match fetched {
                Ok(messages) => messages,
                Err(_) => {
                    publish_receipt_degradation(
                        &state,
                        "AKASHA delivery receipt replay cannot start",
                    )
                    .await;
                    break 'replay;
                }
            };
            // `expires` is the server's promise to end the batch. A broker
            // that died holding the request never keeps it, and the client
            // reconnects underneath a `next()` that would wait forever. The
            // deadline is ours, so a silent batch ends here regardless.
            let deadline = tokio::time::sleep(RECEIPT_BATCH_EXPIRES + RECEIPT_BATCH_GRACE);
            tokio::pin!(deadline);
            loop {
                tokio::select! {
                    _ = state.cancellation.cancelled() => return,
                    _ = connection_lost.cancelled() => {
                        publish_receipt_degradation(&state, "AKASHA delivery broker connection was lost").await;
                        break 'replay;
                    }
                    _ = &mut deadline => break,
                    incoming = messages.next() => {
                        let Some(incoming) = incoming else {
                            break;
                        };
                        let message = match incoming {
                            Ok(message) => message,
                            Err(_) => {
                                publish_receipt_degradation(
                                    &state,
                                    "AKASHA delivery receipt replay failed",
                                )
                                .await;
                                break 'replay;
                            }
                        };
                        let outcome = {
                            let mut tracker = state.receipt_tracker.lock().await;
                            match tracker.ingest(&state.config.room, message.payload.as_ref()) {
                                Ok(outcome) => Ok(outcome),
                                Err(_) => {
                                    tracker.refuse_malformed();
                                    Err(tracker.state())
                                }
                            }
                        };
                        match outcome {
                            Ok(ReceiptIngest::Accepted(receipt)) => {
                                record_point(
                                    state.insula_binding.as_ref(),
                                    "host",
                                    "host",
                                    "receipt_projection",
                                    OutcomeClass::Ok,
                                    None,
                                    Some(("paper_boat_receipt", receipt.event_id.as_str())),
                                );
                                let receipt_state = state.receipt_tracker.lock().await.state();
                                let event = receipt_snapshot(&state, None, receipt_state);
                                let _ = state.receipts.send(serialize(&event));
                            }
                            Ok(ReceiptIngest::Duplicate) => {
                                record_point(
                                    state.insula_binding.as_ref(),
                                    "host",
                                    "host",
                                    "receipt_projection",
                                    OutcomeClass::Ok,
                                    None,
                                    None,
                                );
                            }
                            Ok(ReceiptIngest::Stale) => {
                                record_point(
                                    state.insula_binding.as_ref(),
                                    "host",
                                    "host",
                                    "receipt_projection",
                                    OutcomeClass::Refused,
                                    Some("receipt_stale"),
                                    None,
                                );
                            }
                            Ok(ReceiptIngest::ForeignRoom) => {
                                record_point(
                                    state.insula_binding.as_ref(),
                                    "host",
                                    "host",
                                    "receipt_projection",
                                    OutcomeClass::Refused,
                                    Some("receipt_foreign_room"),
                                    None,
                                );
                            }
                            Err(receipt_state) => {
                                record_point(
                                    state.insula_binding.as_ref(),
                                    "host",
                                    "host",
                                    "receipt_projection",
                                    OutcomeClass::Refused,
                                    Some("receipt_malformed"),
                                    None,
                                );
                                let event = receipt_snapshot(&state, None, receipt_state);
                                let _ = state.receipts.send(serialize(&event));
                            }
                        }
                        if message.ack().await.is_err() {
                            publish_receipt_degradation(
                                &state,
                                "AKASHA delivery receipt acknowledgement failed",
                            )
                            .await;
                            break 'replay;
                        }
                    }
                }
            }
            // A broker restart forgets this memory-only consumer while the
            // client reconnects underneath. The server answers a pull for a
            // missing consumer with an end-of-batch status, never an error,
            // so an empty batch is the only tell. Ask before pulling again;
            // a lost consumer rebuilds through the outer loop, which also
            // clears the degraded state the disconnect left behind.
            let consumer_exists = tokio::select! {
                _ = state.cancellation.cancelled() => return,
                _ = connection_lost.cancelled() => false,
                result = consumer.info() => result.is_ok(),
            };
            if !consumer_exists {
                publish_receipt_degradation(
                    &state,
                    "AKASHA delivery receipt replay consumer was lost",
                )
                .await;
                break 'replay;
            }
        }
        if wait_receipt_retry(&state).await {
            return;
        }
    }
}

async fn publish_receipt_degradation(state: &AppState, reason: &str) {
    let receipt_state = {
        let mut tracker = state.receipt_tracker.lock().await;
        tracker.degraded(reason);
        tracker.state()
    };
    let event = receipt_snapshot(state, None, receipt_state);
    let _ = state.receipts.send(serialize(&event));
}

async fn wait_receipt_retry(state: &AppState) -> bool {
    tokio::select! {
        _ = state.cancellation.cancelled() => true,
        _ = tokio::time::sleep(std::time::Duration::from_secs(1)) => false,
    }
}

fn serialize(value: &impl serde::Serialize) -> String {
    serde_json::to_string(value).expect("typed Host events contain no fallible JSON values")
}

fn new_id() -> String {
    Uuid::new_v4().to_string()
}

#[cfg(test)]
#[path = "server/recall_atomicity_tests.rs"]
mod hardening_recall_atomicity;

#[cfg(test)]
#[path = "server/giga_capture_tests.rs"]
mod giga_capture_tests;

#[cfg(test)]
#[path = "server/command_refusal_tests.rs"]
mod command_refusal_tests;

#[cfg(test)]
mod tests {
    use super::{
        KNOCK_POLL_OBSERVATION_WINDOW, KnockPollObservation, KnockPollObservations,
        app_error_outcome, hallway_projection_changed, host_insula_binding, knock_authority,
        resolve_room_dir,
    };
    use crate::config::{HostConfig, KnockAutonomy};
    use akasha::{AppError, OutcomeClass};
    use protocol::{CommandMeta, Failure, FailureClass};
    use std::time::{Duration, Instant};

    fn config(knock_autonomy: KnockAutonomy) -> HostConfig {
        HostConfig {
            bind: "127.0.0.1:0".parse().expect("test bind"),
            bearer_token: "test-token".into(),
            room_dir: std::path::PathBuf::from("configured-room"),
            state_dir: std::path::PathBuf::from("host-state"),
            house_dir: None,
            house_id: "solarisael".into(),
            room: "kodo".into(),
            spirit: "Kodo".into(),
            session: "test-session".into(),
            database_url: None,
            nats_url: None,
            nats_auth: None,
            knock_autonomy,
            operator: None,
        }
    }

    fn meta(sender_room: &str, sender_spirit: &str) -> CommandMeta {
        CommandMeta {
            schema_version: 1,
            message_id: "message-1".into(),
            house_id: "solarisael".into(),
            sender_room: sender_room.into(),
            sender_spirit: sender_spirit.into(),
            sender_session: "caller-session".into(),
            recipient: "house-host".into(),
            correlation_id: "message-1".into(),
            causation_id: String::new(),
            reply_target: "caller-session".into(),
            idempotency_key: "message-1".into(),
            source_record_refs: Vec::new(),
            scope: "room:kodo:recall_policy".into(),
            visibility: "operator".into(),
            authority_class: "room_state".into(),
            created_at: "2026-08-20T00:00:00.000Z".into(),
            expires_at: "2099-08-20T00:00:00.000Z".into(),
            max_hops: 1,
            projection_id: "hallway".into(),
        }
    }

    fn refusal_code(failure: Failure) -> String {
        assert_eq!(failure.class, FailureClass::NotPermitted);
        failure.code
    }

    #[test]
    fn empty_knock_polls_are_bounded_but_claims_and_transitions_keep_spans() {
        let start = Instant::now();
        let mut observations = KnockPollObservations::default();
        // Many sessions share this one Host state; polling faster must not
        // increase the heartbeat rate.
        for window in 0..3 {
            let base = start + KNOCK_POLL_OBSERVATION_WINDOW * window;
            assert_eq!(
                observations.observe(false, base),
                KnockPollObservation::PollPoint
            );
            for millis in [0, 1, 2_000, 50_000, 299_999] {
                assert_eq!(
                    observations.observe(false, base + Duration::from_millis(millis)),
                    KnockPollObservation::Quiet
                );
            }
        }
        let claimed_at = start + KNOCK_POLL_OBSERVATION_WINDOW * 3;
        for _ in 0..2 {
            assert_eq!(
                observations.observe(true, claimed_at),
                KnockPollObservation::ClaimSpan
            );
        }
        assert_eq!(
            observations.observe(false, claimed_at),
            KnockPollObservation::ClaimSpan,
            "the first empty poll after a claim is an observed transition"
        );
        assert_eq!(
            observations.observe(false, claimed_at),
            KnockPollObservation::PollPoint
        );
        assert_eq!(
            observations.observe(false, claimed_at),
            KnockPollObservation::Quiet
        );
        assert_eq!(
            observations.observe(false, claimed_at + KNOCK_POLL_OBSERVATION_WINDOW),
            KnockPollObservation::PollPoint
        );
    }

    #[test]
    fn host_insula_binding_uses_configured_identity_and_host_session() {
        let binding =
            host_insula_binding(&config(KnockAutonomy::Off)).expect("Host binding is valid");

        assert_eq!(binding.house_id, "solarisael");
        assert_eq!(binding.room, "kodo");
        assert_eq!(binding.spirit, "Kodo");
        assert_eq!(binding.session_id, "host:kodo");
    }

    #[test]
    fn host_observation_outcomes_distinguish_refusals_from_errors() {
        assert_eq!(
            app_error_outcome(&AppError::Invalid("invalid".into())),
            OutcomeClass::Refused
        );
        assert_eq!(
            app_error_outcome(&AppError::Refusal {
                code: "refused",
                message: "refused",
            }),
            OutcomeClass::Refused
        );
        assert_eq!(
            app_error_outcome(&AppError::Config("failed".into())),
            OutcomeClass::Error
        );
    }

    #[test]
    fn knock_authority_refuses_every_caller_while_autonomy_is_off() {
        let config = config(KnockAutonomy::Off);
        let own = knock_authority(&config, &meta("kodo", "Kodo"), &config.spirit)
            .expect_err("a disabled Host must refuse even its own room");
        assert_eq!(refusal_code(own), "knock_autonomy_disabled");
        let foreign = knock_authority(&config, &meta("kintsu", "Kintsu"), &config.spirit)
            .expect_err("a disabled Host must refuse a foreign room");
        assert_eq!(refusal_code(foreign), "knock_autonomy_disabled");
    }

    #[test]
    fn enabled_knock_authority_admits_only_this_hosts_own_room_and_spirit() {
        let config = config(KnockAutonomy::Claim);
        knock_authority(&config, &meta("kodo", "Kodo"), &config.spirit)
            .expect("the Host's own binding is allowed");

        for (room, spirit) in [("kintsu", "Kodo"), ("kodo", "Kintsu"), ("kintsu", "Kintsu")] {
            let error = knock_authority(&config, &meta(room, spirit), &config.spirit)
                .expect_err("a foreign room or spirit must be refused");
            assert_eq!(refusal_code(error), "foreign_knock_authority");
        }
    }

    #[test]
    fn blank_room_dir_uses_configured_room_dir() {
        let config = config(KnockAutonomy::Off);

        let resolved =
            resolve_room_dir(None, &config).expect("empty room_dir uses the configured one");
        assert_eq!(resolved.as_ref(), "configured-room");

        let blank =
            resolve_room_dir(Some("   "), &config).expect("blank room_dir uses the configured one");
        assert_eq!(blank.as_ref(), "configured-room");
    }

    #[test]
    fn caller_selected_room_dir_is_refused() {
        let config = config(KnockAutonomy::Off);

        let rejection = resolve_room_dir(Some("C:/somewhere/else"), &config)
            .expect_err("a foreign room_dir must be rejected");
        assert_eq!(rejection["status"], "rejected");
        assert_eq!(rejection["ok"], false);
    }

    #[test]
    fn canonical_equal_room_dir_is_admitted() {
        let dir = std::env::temp_dir().join(format!("athanor-room-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("test dir");
        let mut config = config(KnockAutonomy::Off);
        config.room_dir = dir.clone();

        let supplied = dir.to_string_lossy().to_string();
        let resolved =
            resolve_room_dir(Some(&supplied), &config).expect("the configured dir is admitted");
        assert_eq!(resolved.as_ref(), dir.to_string_lossy().as_ref());

        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn hallway_projection_rings_once_per_host_observed_revision() {
        assert!(!hallway_projection_changed(None, "quiet", false));
        assert!(hallway_projection_changed(None, "ringing", true));
        assert!(!hallway_projection_changed(
            Some("ringing"),
            "ringing",
            true
        ));
        assert!(hallway_projection_changed(Some("ringing"), "quiet", false));
    }

    #[test]
    fn undelivered_push_does_not_silence_next_turn_reconciliation() {
        let mut fingerprints = std::collections::HashMap::new();
        assert!(super::observe_hallway_projection(
            &mut fingerprints,
            "session",
            "first",
            true,
            true
        ));
        assert!(super::observe_hallway_projection(
            &mut fingerprints,
            "session",
            "second",
            true,
            false
        ));
        assert!(super::observe_hallway_projection(
            &mut fingerprints,
            "session",
            "second",
            true,
            true
        ));
        assert!(!super::observe_hallway_projection(
            &mut fingerprints,
            "session",
            "second",
            true,
            true
        ));
    }
}

/// Spellbook pages against PostgreSQL through the Host's own commands: the
/// load path reads every room's page, and a write is limited to this room and
/// the House.
#[cfg(test)]
mod spellbook_pages_tests {
    use super::{AppState, HOST_RECIPIENT, Host, process_text};
    use serde_json::{Value, json};
    use sqlx::PgPool;
    use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
    use std::str::FromStr;
    use tokio_util::sync::CancellationToken;
    use tokio_util::task::TaskTracker;
    use uuid::Uuid;

    type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

    fn open(pool: PgPool, directory: &std::path::Path) -> TestResult<AppState> {
        let config = crate::config::HostConfig {
            bind: "127.0.0.1:0".parse()?,
            bearer_token: "spellbook-test".into(),
            room_dir: directory.to_path_buf(),
            state_dir: directory.join("host"),
            house_dir: None,
            house_id: "solarisael".into(),
            room: "kodo".into(),
            spirit: "Kodo".into(),
            session: "spellbook-host-session".into(),
            database_url: None,
            nats_url: None,
            nats_auth: None,
            knock_autonomy: crate::config::KnockAutonomy::Off,
            operator: None,
        };
        std::fs::create_dir_all(config.room_state_path().parent().ok_or("room state path")?)?;
        std::fs::create_dir_all(&config.state_dir)?;
        let room_state = json!({
            "room": "kodo", "operator": "Sol", "embodiedSpirit": "Kodo",
            "recallPolicy": {
                "requestedMode": "auto", "resolvedMode": "conversation",
                "workingSetEntries": 0, "recoveryPending": false, "recoveryTerms": [],
                "activeProject": null, "resolutionReason": "test",
                "lastRefreshReason": null, "lastRefreshAt": null,
                "degraded": null, "updatedAt": null
            }
        });
        std::fs::write(config.room_state_path(), room_state.to_string())?;
        Ok(Host::new(
            config,
            Some(pool),
            CancellationToken::new(),
            TaskTracker::new(),
        )?
        .state)
    }

    async fn command(state: &AppState, command_type: &str, request: Option<Value>) -> Value {
        let config = &state.config;
        let message_id = Uuid::new_v4().to_string();
        let mut command = json!({
            "schema_version": protocol::HOST_SCHEMA_VERSION,
            "message_id": message_id, "correlation_id": message_id,
            "idempotency_key": message_id, "causation_id": "",
            "house_id": config.house_id, "sender_room": config.room,
            "sender_spirit": config.spirit, "sender_session": config.session,
            "recipient": HOST_RECIPIENT, "reply_target": config.session,
            "scope": config.scope(), "visibility": "operator", "authority_class": "room_state",
            "created_at": chrono::Utc::now().to_rfc3339(),
            "expires_at": (chrono::Utc::now() + chrono::Duration::minutes(1)).to_rfc3339(),
            "max_hops": 1, "source_record_refs": [],
            "projection_id": protocol::ROUTING_PROJECTION_ID,
            "command_or_event_type": command_type,
        });
        if let Some(request) = request {
            command["routing_request"] = request;
        }
        let response = process_text(state, &command.to_string()).await;
        let event: Value =
            serde_json::from_str(&response.direct[0]).expect("the routing result is JSON");
        event["result"].clone()
    }

    async fn write(state: &AppState, scope: &str, page: Value) -> Value {
        let request = json!({"scope": scope, "page": page});
        command(state, protocol::SPELLBOOK_WRITE, Some(request)).await
    }

    async fn stored(pool: &PgPool, scope: &str) -> TestResult<Option<Value>> {
        let page: Option<sqlx::types::Json<Value>> =
            sqlx::query_scalar("SELECT page FROM spellbook_pages WHERE scope = $1")
                .bind(scope)
                .fetch_optional(pool)
                .await?;
        Ok(page.map(|sqlx::types::Json(page)| page))
    }

    fn familiar(id: &str) -> Value {
        json!({"id": id, "name": id, "lane": "smol-scout", "description": "Works."})
    }

    fn require(condition: bool, message: impl Into<String>) -> TestResult {
        if condition {
            Ok(())
        } else {
            Err(message.into().into())
        }
    }

    async fn prove(state: &AppState, pool: &PgPool) -> TestResult {
        let house =
            json!({"version": 1, "collective": "familiars", "familiars": [familiar("scout")]});
        let kintsu = json!({"collective": "wardens", "familiars": [familiar("lavra")]});
        for (scope, page) in [("house", &house), ("kintsu", &kintsu)] {
            sqlx::query("INSERT INTO spellbook_pages (scope, page) VALUES ($1, $2)")
                .bind(scope)
                .bind(sqlx::types::Json(page))
                .execute(pool)
                .await?;
        }

        // Load path: this room sees another room's familiar with its origin.
        let status = command(state, protocol::FAMILIAR_STATUS, None).await;
        require(status["ok"] == true, format!("status: {status}"))?;
        require(
            status["pages"]["house"] == house,
            "status shows the House page",
        )?;
        require(status["pages"]["room"].is_null(), "kodo has no page yet")?;
        let lavra = json!({"task": "Read the target.", "familiar": "lavra",
            "lessonBodies": ["Read exact sources before acting."]});
        let dispatched = command(state, protocol::ROUTING_DISPATCH, Some(lavra)).await;
        require(dispatched["ok"] == true, format!("dispatch: {dispatched}"))?;
        require(
            dispatched["familiar"]["origin"] == "kintsu",
            "lavra comes from kintsu",
        )?;
        require(
            dispatched["spellbook"]["collective"] == "wardens",
            "identity from kintsu",
        )?;

        // Own room: accepted and visible in the post-write status.
        let own = json!({"familiars": [familiar("keeper")]});
        let receipt = write(state, "kodo", own.clone()).await;
        require(receipt["ok"] == true, format!("own room write: {receipt}"))?;
        require(
            receipt["status"]["pages"]["room"] == own,
            "post-write status",
        )?;
        require(stored(pool, "kodo").await? == Some(own), "kodo row written")?;

        // House: accepted.
        let guided = json!({"version": 1, "collective": "familiars", "guide": "Organs.",
            "familiars": [familiar("scout")]});
        let receipt = write(state, "house", guided.clone()).await;
        require(receipt["ok"] == true, format!("house write: {receipt}"))?;
        require(
            stored(pool, "house").await? == Some(guided.clone()),
            "house row written",
        )?;

        // Another room: refused, and its row is untouched.
        let receipt = write(state, "kintsu", json!({"familiars": []})).await;
        require(receipt["ok"] == false, format!("foreign write: {receipt}"))?;
        require(
            receipt["errors"][0]
                .as_str()
                .is_some_and(|error| error.contains("scope 'kintsu' is neither this room")),
            format!("foreign refusal: {receipt}"),
        )?;
        require(
            stored(pool, "kintsu").await? == Some(kintsu),
            "kintsu row untouched",
        )?;

        // A House page that would break kodo's page: refused, row untouched.
        let versionless = json!({"collective": "familiars", "familiars": [familiar("scout")]});
        let receipt = write(state, "house", versionless).await;
        require(
            receipt["ok"] == false,
            format!("breaking house write: {receipt}"),
        )?;
        let errors = receipt["errors"].to_string();
        require(
            errors.contains("Room 'kodo' would break"),
            format!("names kodo: {errors}"),
        )?;
        require(
            stored(pool, "house").await? == Some(guided),
            "house row untouched",
        )?;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL; creates and drops one isolated schema"]
    async fn spellbook_pages_load_every_room_and_write_only_this_room_or_the_house() {
        let url = std::env::var("ATHANOR_SUBSTRATE_TEST_DATABASE_URL")
            .expect("the spellbook proof requires a dedicated PostgreSQL URL");
        let lower = url.to_ascii_lowercase();
        assert!(
            !lower.contains("solarisael_memory") && !lower.contains("solarisael-house"),
            "refusing a live or production-looking database"
        );
        let options = PgConnectOptions::from_str(&url).expect("dedicated test URL must be valid");
        let admin = PgPoolOptions::new()
            .max_connections(1)
            .connect_with(options.clone())
            .await
            .expect("isolated database must be reachable");
        let schema = format!("athanor_spellbook_test_{}", Uuid::new_v4().simple());
        sqlx::query(&format!("CREATE SCHEMA {schema}"))
            .execute(&admin)
            .await
            .expect("isolated spellbook schema must create");
        let directory = std::env::temp_dir().join(format!("athanor-spellbook-{}", Uuid::new_v4()));
        let connection_schema = schema.clone();
        let outcome: TestResult = async {
            let pool = PgPoolOptions::new()
                .max_connections(4)
                .after_connect(move |connection, _meta| {
                    let schema = connection_schema.clone();
                    Box::pin(async move {
                        sqlx::query(&format!("SET search_path TO {schema}, public"))
                            .execute(connection)
                            .await?;
                        Ok(())
                    })
                })
                .connect_with(options)
                .await?;
            akasha::migrations::run_migrations(&pool).await?;
            let state = open(pool.clone(), &directory)?;
            prove(&state, &pool).await
        }
        .await;
        sqlx::query(&format!("DROP SCHEMA IF EXISTS {schema} CASCADE"))
            .execute(&admin)
            .await
            .expect("isolated spellbook schema must drop");
        let _ = std::fs::remove_dir_all(&directory);
        outcome.expect("spellbook pages contract");
    }
}
