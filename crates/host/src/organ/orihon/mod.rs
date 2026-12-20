mod change;
pub(crate) mod live;
mod mode;
mod navigator;
pub(crate) mod transcripts;
mod tree;
mod zoom;

use super::worker_lifecycle::{self, BoundOwner};
use crate::HostConfig;
use change::{ModeWrite, change_mode};
use hearth::orihon::live::{LIVE_INSTRUCTIONS, LIVE_VERSION};
use hearth::orihon::{
    CaptureBatch, FolderSettings, Kind, Mode, ReadRequest, Record, RecordingDefaults,
    RecordingState,
};
use origami::orihon::live::store::Prefix;
use protocol::organ::{OrganOperation, OrganRequest, OrganTargetScope};
use protocol::{CommandMeta, ProtocolErrorBody, ResponsePayload};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::collections::HashSet;
use std::io::Write;
use tokio::time::{Duration, Instant};

/// How long a live turn waits for its view unless it names its own wait.
const TURN_WAIT_MS: u64 = 120_000;
const MAX_TURN_WAIT_MS: u64 = 600_000;
/// The serialized stable prefix a room stores and its compactor resends.
const MAX_PREFIX_BYTES: usize = 4 * 1024 * 1024;
/// Worker bindings a task child's view follows up to the session it works for.
const LINEAGE_HOPS: usize = 16;

pub(crate) async fn initialize_session(
    host: &HostConfig,
    pool: Option<&PgPool>,
    spirit: &str,
    session: &str,
) -> Result<(), ProtocolErrorBody> {
    if host.akasha_enabled() {
        let pool = pool.ok_or_else(|| invalid("Orihon PostgreSQL storage is unavailable"))?;
        let mut transaction = mode::lock_pg(pool, &host.room).await?;
        mode::load_or_initialize_pg(&mut transaction, &host.room, spirit, session).await?;
        transaction.commit().await.map_err(database_error)?;

        return Ok(());
    }

    let host = host.clone();
    let spirit = spirit.to_owned();
    let session = session.to_owned();

    tokio::task::spawn_blocking(move || {
        let _lock = mode::lock_file(&host)?;
        mode::load_or_initialize_file(&host, &spirit, &session)?;
        Ok(())
    })
    .await
    .map_err(|_| invalid("Orihon session initialization did not complete"))?
}

/// `orihon_turn`. A live turn names its generation, frontier, stable prefix and model; a task
/// child names nothing, because its worker lineage is the authority.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct TurnParams {
    generation: Option<String>,
    purpose: Purpose,
    through_source_id: Option<String>,
    prefix: Option<Prefix>,
    wait_ms: Option<u64>,
    model: Option<live::TurnModel>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Purpose {
    Turn,
    Subagent,
}

/// What a durable mode change or capture asks of the room's live owner.
enum Effect {
    None,
    /// A capture appended records: a message boundary. File rooms pass the records on.
    Boundary(Vec<Record>),
    /// An explicit change into fold mode: the session takes part.
    Join {
        folder: FolderSettings,
        explicit: bool,
    },
    /// An explicit change into log or off: the session stops taking part.
    Leave,
}

impl Effect {
    async fn apply(self, live: &live::Room, session: &str) {
        match self {
            Self::None => {}
            Self::Boundary(records) => live.boundary(records),
            Self::Join { folder, explicit } => {
                live.join(session.to_owned(), folder, explicit).await;
            }
            Self::Leave => live.leave(session.to_owned()).await,
        }
    }
}

pub(super) async fn call(
    host: &HostConfig,
    pool: Option<&PgPool>,
    meta: &CommandMeta,
    request: OrganRequest,
    live: &live::Room,
) -> ResponsePayload<Value> {
    match execute(host, pool, meta, request, live).await {
        Ok(result) => ResponsePayload::Result { result },
        Err(error) => ResponsePayload::Error { error },
    }
}

async fn execute(
    host: &HostConfig,
    pool: Option<&PgPool>,
    meta: &CommandMeta,
    request: OrganRequest,
    live: &live::Room,
) -> Result<Value, ProtocolErrorBody> {
    if request.target_scope != OrganTargetScope::Room {
        return Err(invalid("Orihon is bound to one room"));
    }
    match request.operation {
        OrganOperation::Unfold => {
            let unfold = serde_json::from_value(Value::Object(request.params))
                .map_err(|_| invalid("invalid Orihon unfold request"))?;
            return tree::unfold(host, pool, unfold).await;
        }
        OrganOperation::OrihonZoom => {
            let zoom: zoom::Request = serde_json::from_value(Value::Object(request.params))
                .map_err(|_| invalid("invalid Orihon zoom request"))?;
            if zoom.requires_live_view() && !session_is_live(host, pool, meta).await? {
                return Err(live::not_live(
                    "zoom(id, n) requires Orihon live fold mode (<chat> view); this session is not in fold mode. Use `orihon` (query, day, turnNo, or afterSeq) to read recorded turns in log mode, `zoom(name)` for a task child's log, or enable `/orihon fold`.",
                ));
            }
            return zoom::zoom(host, pool, zoom).await;
        }
        OrganOperation::OrihonDate => {
            let date: zoom::DateRequest = serde_json::from_value(Value::Object(request.params))
                .map_err(|_| invalid("invalid Orihon date request"))?;
            if !session_is_live(host, pool, meta).await? {
                return Err(live::not_live(
                    "date(id) requires Orihon live fold mode (<chat> view); this session is not in fold mode. Use `orihon` (query, day, turnNo, or afterSeq) to read recorded timestamps in log mode, or enable `/orihon fold`.",
                ));
            }
            return zoom::date(host, pool, date).await;
        }
        OrganOperation::OrihonTurn => {
            let params = serde_json::from_value(Value::Object(request.params))
                .map_err(|_| invalid("invalid Orihon turn request"))?;
            return turn(host, pool, meta, params, live).await;
        }
        OrganOperation::Orihon if request.params.contains_key("query") => {
            let navigation = serde_json::from_value(Value::Object(request.params))
                .map_err(|_| invalid("invalid Orihon navigation request"))?;
            return navigator::navigate(host, pool, navigation).await;
        }
        _ => {}
    }
    if !host.akasha_enabled() {
        let host = host.clone();
        let spirit = meta.sender_spirit.clone();
        let writer = meta.sender_session.clone();
        let owner = live.clone();
        let (result, effect) = tokio::task::spawn_blocking(move || {
            file_call(&host, &spirit, &writer, request, &owner)
        })
        .await
        .map_err(|_| invalid("Orihon file operation did not complete"))??;
        effect.apply(live, &meta.sender_session).await;
        return Ok(result);
    }
    let pool = pool.ok_or_else(|| invalid("Orihon PostgreSQL storage is unavailable"))?;

    pg_call(host, pool, meta, request, live).await
}

async fn pg_call(
    host: &HostConfig,
    pool: &PgPool,
    meta: &CommandMeta,
    request: OrganRequest,
    live: &live::Room,
) -> Result<Value, ProtocolErrorBody> {
    if request.operation == OrganOperation::Orihon {
        let read = decode_read(request)?;
        let receipt = origami::orihon::read_pg(pool, &host.room, read)
            .await
            .map_err(storage_error)?;
        return read_result(receipt);
    }

    // Mode changes cannot overtake an accepted capture in another Host process.
    let mut transaction = mode::lock_pg(pool, &host.room).await?;
    let (mut defaults, mut state) = mode::load_or_initialize_pg(
        &mut transaction,
        &host.room,
        &meta.sender_spirit,
        &meta.sender_session,
    )
    .await?;
    match request.operation {
        OrganOperation::OrihonMode => {
            let (write, effect) = change_mode(&mut state, request)?;

            if write == ModeWrite::NewGeneration {
                state.generation_start_seq =
                    mode::generation_start_pg(&mut transaction, &host.room).await?;
            }
            if write != ModeWrite::Status {
                mode::save_pg(
                    &mut transaction,
                    &host.room,
                    &meta.sender_spirit,
                    &meta.sender_session,
                    &state,
                )
                .await?;
                defaults = mode::defaults(&state);
            }
            transaction.commit().await.map_err(database_error)?;
            effect.apply(live, &meta.sender_session).await;
            Ok(mode_result(
                &state,
                &defaults,
                &meta.sender_spirit,
                &meta.sender_session,
                live,
            ))
        }
        OrganOperation::OrihonCapture => {
            let batch = capture_batch(host, request, &state)?;
            if state.mode == Mode::Off {
                let result = off_result(&state);
                transaction.commit().await.map_err(database_error)?;
                return Ok(result);
            }
            let receipt = origami::orihon::append_pg_in_transaction(
                &mut transaction,
                &host.room,
                &meta.sender_session,
                batch,
            )
            .await
            .map_err(storage_error)?;
            transaction.commit().await.map_err(database_error)?;
            // The owner reads accepted records from PostgreSQL; the file export only mirrors.
            if receipt.appended > 0 {
                live.boundary(Vec::new());
            }
            let result = capture_result(&state, &receipt);
            let directory = host.room_dir.join(hearth::orihon::DIRECTORY);
            let room = host.room.clone();
            tokio::task::spawn_blocking(move || {
                origami::orihon::export_file(&directory, &room, &receipt.accepted_records)
            })
            .await
            .map_err(|_| {
                invalid(
                    "Orihon accepted records; file export did not complete. Retry the same batch.",
                )
            })?
            .map_err(storage_error)?;
            Ok(result)
        }
        _ => Err(invalid("unsupported Orihon operation")),
    }
}

fn file_call(
    host: &HostConfig,
    spirit: &str,
    writer: &str,
    request: OrganRequest,
    live: &live::Room,
) -> Result<(Value, Effect), ProtocolErrorBody> {
    let directory = host.room_dir.join(hearth::orihon::DIRECTORY);
    if request.operation == OrganOperation::Orihon {
        let receipt = origami::orihon::read_file(&directory, &host.room, decode_read(request)?)
            .map_err(storage_error)?;
        return Ok((read_result(receipt)?, Effect::None));
    }
    let _lock = mode::lock_file(host)?;
    let (mut settings, mut defaults, mut state) =
        mode::load_or_initialize_file(host, spirit, writer)?;
    match request.operation {
        OrganOperation::OrihonMode => {
            let (write, effect) = change_mode(&mut state, request)?;

            if write == ModeWrite::NewGeneration {
                state.generation_start_seq = mode::generation_start_file(host)?;
            }
            if write != ModeWrite::Status {
                mode::update_file(&mut settings, spirit, writer, &state)?;
                mode::save_file(host, &settings)?;
                defaults = mode::defaults(&state);
            }
            Ok((mode_result(&state, &defaults, spirit, writer, live), effect))
        }
        OrganOperation::OrihonCapture => {
            let batch = capture_batch(host, request, &state)?;
            if state.mode == Mode::Off {
                return Ok((off_result(&state), Effect::None));
            }
            let receipt = origami::orihon::append_file(&directory, &host.room, writer, batch)
                .map_err(storage_error)?;
            let result = capture_result(&state, &receipt);
            let effect = if receipt.appended > 0 {
                Effect::Boundary(receipt.accepted_records)
            } else {
                Effect::None
            };
            Ok((result, effect))
        }
        _ => Err(invalid("unsupported Orihon operation")),
    }
}

/// `orihon_turn`. A live turn waits for the persisted chat view through its frontier; a task
/// child gets the view as built, cut at its first unbuilt line.
async fn turn(
    host: &HostConfig,
    pool: Option<&PgPool>,
    meta: &CommandMeta,
    params: TurnParams,
    live: &live::Room,
) -> Result<Value, ProtocolErrorBody> {
    let started = Instant::now();
    let TurnParams {
        generation,
        purpose,
        through_source_id,
        prefix,
        wait_ms,
        model,
    } = params;
    if let Purpose::Subagent = purpose {
        if generation.is_some()
            || through_source_id.is_some()
            || prefix.is_some()
            || wait_ms.is_some()
            || model.is_some()
        {
            return Err(invalid(
                "a task child's view takes no generation, throughSourceId, prefix, waitMs or model",
            ));
        }
        let (spirit, session) = lineage_root(host, pool, &meta.sender_session).await?;
        let root = mode::session_state(host, pool, &spirit, &session).await?;
        if !matches!(root, Some(state) if state.mode == Mode::Fold) {
            return Err(live::not_live(
                "the session this task child works for is not in fold mode",
            ));
        }
        return live.subagent().await;
    }
    let (Some(generation), Some(prefix), Some(model)) = (generation, prefix, model) else {
        return Err(invalid("a live turn requires generation, prefix and model"));
    };
    let state = mode::session_state(host, pool, &meta.sender_spirit, &meta.sender_session)
        .await?
        .ok_or_else(|| invalid("Orihon session settings are not initialized"))?;
    if state.mode != Mode::Fold {
        return Err(live::not_live("this session is not in fold mode"));
    }
    if state.generation != generation {
        return Err(ProtocolErrorBody::application(
            "orihon_generation_changed",
            "Orihon generation changed; establish a new session baseline before this turn",
        )
        .build());
    }
    let wait = wait_ms.unwrap_or(TURN_WAIT_MS);
    if !(1..=MAX_TURN_WAIT_MS).contains(&wait) {
        return Err(invalid("waitMs must be 1 through 600000"));
    }
    validate_prefix(&prefix)?;
    let folder = state
        .folder
        .ok_or_else(|| invalid("fold mode requires a folder configuration"))?;
    live.turn(live::TurnRequest {
        session: meta.sender_session.clone(),
        generation_start_seq: state.generation_start_seq,
        through_source_id,
        prefix,
        model,
        folder,
        started,
        deadline: started + Duration::from_millis(wait),
    })
    .await
}

/// The stable prompt the compactor resends: the Orihon instructions as one exact system part,
/// tools with unique names and object schemas, and at most 4 MiB serialized.
fn validate_prefix(prefix: &Prefix) -> Result<(), ProtocolErrorBody> {
    let refuse =
        |message: &str| ProtocolErrorBody::application("orihon_prefix_invalid", message).build();
    if !prefix.system.iter().any(|part| part == LIVE_INSTRUCTIONS) {
        return Err(refuse(
            "one system part must be the Orihon instructions exactly",
        ));
    }
    let mut names = HashSet::with_capacity(prefix.tools.len());
    for tool in &prefix.tools {
        if tool.name.trim().is_empty() || !names.insert(tool.name.as_str()) {
            return Err(refuse("tool names must be unique and not blank"));
        }
        if !tool.input_schema.is_object() {
            return Err(refuse("every tool inputSchema must be a JSON object"));
        }
    }
    let mut size = ByteCount(0);
    if serde_json::to_writer(&mut size, prefix).is_err() || size.0 > MAX_PREFIX_BYTES {
        return Err(refuse("the prefix must serialize to at most 4 MiB"));
    }
    Ok(())
}

/// Counts serialized bytes without keeping them.
struct ByteCount(usize);

impl Write for ByteCount {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// True when this session — or the swarm owner a task child works for — is in Orihon `fold` mode.
async fn session_is_live(
    host: &HostConfig,
    pool: Option<&PgPool>,
    meta: &CommandMeta,
) -> Result<bool, ProtocolErrorBody> {
    if let Some(state) =
        mode::session_state(host, pool, &meta.sender_spirit, &meta.sender_session).await?
    {
        return Ok(state.mode == Mode::Fold);
    }
    match lineage_root(host, pool, &meta.sender_session).await {
        Ok((spirit, session)) => {
            let root = mode::session_state(host, pool, &spirit, &session).await?;
            Ok(matches!(root, Some(state) if state.mode == Mode::Fold))
        }
        Err(error)
            if matches!(
                error.code.as_str(),
                "orihon_lineage_pending" | "orihon_not_live"
            ) =>
        {
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

/// The session a task child works for: from each bound session to its swarm's owner, until a
/// session no lifecycle instance is bound to. Every link must still be live work.
async fn lineage_root(
    host: &HostConfig,
    pool: Option<&PgPool>,
    child: &str,
) -> Result<(String, String), ProtocolErrorBody> {
    let mut link = bound_owner(host, pool, child).await?.ok_or_else(|| {
        ProtocolErrorBody::application(
            "orihon_lineage_pending",
            "this session is not bound to a task yet",
        )
        .retryable(true)
        .build()
    })?;
    for _ in 0..LINEAGE_HOPS {
        if !link.live {
            return Err(live::not_live("a task this child works for has ended"));
        }
        match bound_owner(host, pool, &link.session).await? {
            Some(parent) => link = parent,
            None => return Ok((link.spirit, link.session)),
        }
    }
    Err(invalid(&format!(
        "this task child's worker lineage is deeper than {LINEAGE_HOPS} bindings"
    )))
}

/// The owner of the swarm holding the newest lifecycle instance bound to `session` in this
/// Host's house and room, read from the store the Host's worker lifecycle writes.
async fn bound_owner(
    host: &HostConfig,
    pool: Option<&PgPool>,
    session: &str,
) -> Result<Option<BoundOwner>, ProtocolErrorBody> {
    if !host.akasha_enabled() {
        let host = host.clone();
        let session = session.to_owned();
        return tokio::task::spawn_blocking(move || worker_lifecycle::bound_owner(&host, &session))
            .await
            .map_err(|_| invalid("Orihon worker lineage lookup did not complete"))?;
    }
    let pool = pool.ok_or_else(|| invalid("Orihon PostgreSQL storage is unavailable"))?;
    let owner: Option<(String, String, bool)> = sqlx::query_as(
        "SELECT s.owner_spirit, s.owner_session,
                i.state <> 'retired' AND i.settled_outcome IS NULL AND s.disposed_at IS NULL
         FROM worker_lifecycle.instances i
         JOIN worker_lifecycle.books b ON b.book_id = i.book_id
         JOIN worker_lifecycle.swarms s ON s.swarm_id = b.swarm_id
         WHERE i.bound_session = $1 AND s.house_id = $2 AND s.room = $3
         ORDER BY i.updated_at DESC, i.instance_id DESC LIMIT 1",
    )
    .bind(session)
    .bind(&host.house_id)
    .bind(&host.room)
    .fetch_optional(pool)
    .await
    .map_err(database_error)?;
    Ok(owner.map(|(spirit, session, live)| BoundOwner {
        spirit,
        session,
        live,
    }))
}

fn decode_read(request: OrganRequest) -> Result<ReadRequest, ProtocolErrorBody> {
    serde_json::from_value(Value::Object(request.params))
        .map_err(|_| invalid("invalid Orihon read bounds"))
}

fn read_result(receipt: hearth::orihon::ReadReceipt) -> Result<Value, ProtocolErrorBody> {
    let mut value =
        serde_json::to_value(receipt).map_err(|_| invalid("Orihon read serialization failed"))?;
    value["ok"] = json!(true);
    value["authority"] = json!("provenance");
    Ok(value)
}

fn capture_batch(
    host: &HostConfig,
    mut request: OrganRequest,
    state: &RecordingState,
) -> Result<CaptureBatch, ProtocolErrorBody> {
    let generation = request.params.remove("generation");
    if generation.as_ref().and_then(Value::as_str) != Some(state.generation.as_str()) {
        return Err(ProtocolErrorBody::application(
            "orihon_generation_changed",
            "Orihon generation changed; establish a new session baseline before capture",
        )
        .build());
    }
    let mut batch: CaptureBatch = serde_json::from_value(Value::Object(request.params))
        .map_err(|_| invalid("invalid Orihon capture batch"))?;
    let operator = crate::store::RoomStateStore::new(host.room_state_path(), host.room.clone())
        .identity(&host.spirit)
        .map_err(|_| invalid("Orihon requires the bound operator display name"))?
        .operator;
    for record in &mut batch.records {
        match record.kind {
            Kind::User | Kind::Note => {
                record.speaker.clone_from(&operator);
            }
            Kind::Talk => record.speaker.clone_from(&host.spirit),
            _ => {}
        }
        if !host.bearer_token.is_empty() && record.text.contains(&host.bearer_token) {
            record.text = record.text.replace(&host.bearer_token, "[REDACTED]");
            record.redacted = true;
        }
        if let Some(fold_text) = record.fold_text.as_mut()
            && !host.bearer_token.is_empty()
            && fold_text.contains(&host.bearer_token)
        {
            *fold_text = fold_text.replace(&host.bearer_token, "[REDACTED]");
            record.redacted = true;
        }
    }
    Ok(batch)
}

fn mode_result(
    state: &RecordingState,
    defaults: &RecordingDefaults,
    spirit: &str,
    session: &str,
    live: &live::Room,
) -> Value {
    json!({"ok":true,"mode":state.mode,"generation":state.generation,"generationStartSeq":state.generation_start_seq,"folder":state.folder,
        "defaults": defaults, "spirit": spirit, "sourceSession": session,
        "supportedModes":["off","log","fold"],
        "instructions":LIVE_INSTRUCTIONS,"instructionsVersion":LIVE_VERSION,
        "liveStatus":live.status()})
}

fn off_result(state: &RecordingState) -> Value {
    json!({"ok":true,"mode":"off","generation":state.generation,"acceptedSourceIds":[],"appended":0,"replayed":0})
}

fn capture_result(state: &RecordingState, receipt: &hearth::orihon::CaptureReceipt) -> Value {
    json!({"ok":true,"mode":state.mode,"generation":state.generation,"acceptedSourceIds":receipt.accepted_source_ids,"appended":receipt.appended,"replayed":receipt.replayed})
}

fn invalid(message: &str) -> ProtocolErrorBody {
    ProtocolErrorBody::application("invalid_params", message).build()
}

fn storage_error(error: origami::orihon::Error) -> ProtocolErrorBody {
    use origami::orihon::Error;
    match error {
        Error::Invalid(message) => invalid(&message),
        Error::Refusal { code, message } => ProtocolErrorBody::application(code, message).build(),
        Error::Database(error) => database_error(error),
        error @ Error::Io { .. } => ProtocolErrorBody::application("orihon_io", error.to_string())
            .retryable(true)
            .build(),
    }
}

fn database_error(_error: sqlx::Error) -> ProtocolErrorBody {
    ProtocolErrorBody::application("database", "Orihon database operation failed")
        .retryable(true)
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::KnockAutonomy;
    use tokio_util::sync::CancellationToken;

    #[test]
    fn hosted_mode_without_a_model_does_not_set_a_default() {
        let mut state = RecordingState {
            mode: Mode::Log,
            generation: uuid::Uuid::new_v4().to_string(),
            generation_start_seq: 0,
            folder: None,
        };
        let request = serde_json::from_value(json!({
            "operation": "orihon_mode",
            "params": {"mode": "fold", "backend": "hosted"}
        }))
        .unwrap();

        assert!(change_mode(&mut state, request).is_err());
        assert_eq!(state.mode, Mode::Log);
        assert_eq!(state.folder, None);
    }

    struct OrihonTestRoom {
        root: std::path::PathBuf,
        host: HostConfig,
    }

    impl OrihonTestRoom {
        fn new() -> Self {
            let root = std::env::temp_dir()
                .join(format!("athanor-orihon-zoom-gate-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(root.join("room")).expect("create room dir");
            std::fs::create_dir_all(root.join("state")).expect("create state dir");
            let host = HostConfig {
                bind: "127.0.0.1:0".parse().unwrap(),
                bearer_token: "test-token".into(),
                room_dir: root.join("room"),
                state_dir: root.join("state"),
                house_dir: None,
                house_id: "house-test".into(),
                room: "test-room".into(),
                spirit: "Test".into(),
                session: "host-session".into(),
                database_url: None,
                nats_url: None,
                nats_auth: None,
                knock_autonomy: KnockAutonomy::Off,
                operator: Some("Operator".into()),
            };
            crate::store::atomic_json_write(
                &host.room_state_path(),
                &json!({
                    "room": "test-room",
                    "operator": "Operator",
                    "agentName": "Test",
                    "embodiedSpirit": "Test"
                }),
            )
            .expect("write room state");
            Self { root, host }
        }

        fn meta(&self, session: &str) -> CommandMeta {
            CommandMeta {
                schema_version: 1,
                message_id: uuid::Uuid::new_v4().to_string(),
                house_id: self.host.house_id.clone(),
                sender_room: self.host.room.clone(),
                sender_spirit: self.host.spirit.clone(),
                sender_session: session.into(),
                recipient: "house-host".into(),
                correlation_id: "req".into(),
                causation_id: String::new(),
                reply_target: session.into(),
                idempotency_key: uuid::Uuid::new_v4().to_string(),
                source_record_refs: vec![],
                scope: "room:test-room:orihon".into(),
                visibility: "operator".into(),
                authority_class: "room_state".into(),
                created_at: "2026-12-03T10:00:00Z".into(),
                expires_at: "2099-01-01T00:00:00Z".into(),
                max_hops: 1,
                projection_id: "orihon".into(),
            }
        }
    }

    impl Drop for OrihonTestRoom {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn organ_req(operation: OrganOperation, params: Value) -> OrganRequest {
        OrganRequest {
            operation,
            params: params.as_object().cloned().unwrap_or_default(),
            target_scope: OrganTargetScope::Room,
        }
    }

    #[tokio::test]
    async fn date_and_live_zoom_return_orihon_not_live_outside_fold_and_succeed_in_fold_mode() {
        let room = OrihonTestRoom::new();
        let live = live::Room::default();
        let cancel = CancellationToken::new();
        let sessions = std::sync::Arc::new(std::sync::Mutex::new(vec![
            "session-a".to_owned(),
            "session-b".to_owned(),
        ]));
        let sessions_ref = sessions.clone();
        let registered: live::Registered = Box::new(move || {
            let list = sessions_ref.lock().unwrap().clone();
            Box::pin(async move { list })
        });
        let owner = tokio::spawn(live::serve(
            live.clone(),
            room.host.clone(),
            None,
            registered,
            cancel.clone(),
        ));
        tokio::time::timeout(Duration::from_secs(5), async {
            while !live.status()["lastError"].is_null() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("live owner starts");

        let meta_a = room.meta("session-a");
        let meta_b = room.meta("session-b");

        // Initialize session-a (defaults to Mode::Log) and capture a user line + child work report.
        let mode_res = match call(
            &room.host,
            None,
            &meta_a,
            organ_req(OrganOperation::OrihonMode, json!({})),
            &live,
        )
        .await
        {
            ResponsePayload::Result { result } => result,
            ResponsePayload::Error { error } => panic!("unexpected mode error: {error:?}"),
        };
        assert_eq!(mode_res["mode"], "log");
        let generation = mode_res["generation"].as_str().unwrap().to_owned();

        let cap_res = call(
            &room.host,
            None,
            &meta_a,
            organ_req(
                OrganOperation::OrihonCapture,
                json!({
                    "generation": generation,
                    "harness": "omp",
                    "sourceSession": "session-a",
                    "records": [
                        {
                            "sourceId": "u1:user",
                            "parentUserId": null,
                            "kind": "user",
                            "speaker": "Operator",
                            "text": "hello from log mode",
                            "saidAt": "2026-12-03T10:00:00Z",
                            "timestampObserved": false
                        },
                        {
                            "sourceId": "w1:report",
                            "parentUserId": "u1:user",
                            "kind": "work",
                            "speaker": "OMP combined task report scout",
                            "text": "[scout] checked the map",
                            "saidAt": "2026-12-03T10:01:00Z",
                            "timestampObserved": false,
                            "children": [{ "name": "scout", "session": "child-session-1" }]
                        }
                    ]
                }),
            ),
            &live,
        )
        .await;
        assert!(matches!(cap_res, ResponsePayload::Result { .. }), "{cap_res:?}");

        // In default log mode: date(id), zoom(id, n), and zoom(id, 1, rawOffset) return orihon_not_live.
        for (op, params) in [
            (OrganOperation::OrihonDate, json!({ "id": 0 })),
            (OrganOperation::OrihonZoom, json!({ "id": 0, "n": 1 })),
            (
                OrganOperation::OrihonZoom,
                json!({ "id": 0, "n": 1, "rawOffset": 0 }),
            ),
        ] {
            match call(&room.host, None, &meta_a, organ_req(op, params), &live).await {
                ResponsePayload::Error { error } => {
                    assert_eq!(error.code, "orihon_not_live", "expected orihon_not_live: {error:?}");
                    assert!(
                        error.message.contains("orihon") && error.message.contains("/orihon fold"),
                        "actionable guidance missing: {}",
                        error.message
                    );
                }
                ResponsePayload::Result { result } => {
                    panic!("expected orihon_not_live in log mode, got {result}")
                }
            }
        }

        // Malformed zoom selector still returns invalid_params (not orihon_not_live).
        match call(
            &room.host,
            None,
            &meta_a,
            organ_req(OrganOperation::OrihonZoom, json!({ "id": 0, "n": 1, "name": "scout" })),
            &live,
        )
        .await
        {
            ResponsePayload::Error { error } => assert_eq!(error.code, "invalid_params"),
            ResponsePayload::Result { result } => panic!("expected invalid_params, got {result}"),
        }

        // Child-log zoom(name) still works in log mode from the stored room book.
        match call(
            &room.host,
            None,
            &meta_a,
            organ_req(OrganOperation::OrihonZoom, json!({ "name": "scout" })),
            &live,
        )
        .await
        {
            ResponsePayload::Result { result } => {
                assert_eq!(result["ok"], true);
                assert_eq!(result["children"][0]["session"], "child-session-1");
            }
            ResponsePayload::Error { error } => panic!("zoom(name) should work in log mode: {error:?}"),
        }

        // Initialize session-b in log mode BEFORE session-a switches to fold mode.
        let mode_b = call(
            &room.host,
            None,
            &meta_b,
            organ_req(OrganOperation::OrihonMode, json!({})),
            &live,
        )
        .await;
        assert!(matches!(mode_b, ResponsePayload::Result { .. }));

        // Switch session-a to fold mode; live owner ingests the 2 captured records into units 0 and 1.
        let fold_res = call(
            &room.host,
            None,
            &meta_a,
            organ_req(
                OrganOperation::OrihonMode,
                json!({ "mode": "fold", "model": "proof:unused" }),
            ),
            &live,
        )
        .await;
        assert!(matches!(fold_res, ResponsePayload::Result { .. }), "{fold_res:?}");

        tokio::time::timeout(Duration::from_secs(5), async {
            while live.status()["units"].as_u64().unwrap_or(0) < 2 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("live owner ingests captured units");

        // In fold mode, date(0), zoom(0, 1), and zoom(0, 1, rawOffset: 0) succeed.
        match call(
            &room.host,
            None,
            &meta_a,
            organ_req(OrganOperation::OrihonDate, json!({ "id": 0 })),
            &live,
        )
        .await
        {
            ResponsePayload::Result { result } => {
                assert_eq!(result["ok"], true);
                assert_eq!(result["id"], 0);
                assert_eq!(result["saidAt"], "2026-12-03T10:00:00Z");
            }
            ResponsePayload::Error { error } => panic!("date(0) failed in fold mode: {error:?}"),
        }
        match call(
            &room.host,
            None,
            &meta_a,
            organ_req(OrganOperation::OrihonZoom, json!({ "id": 0, "n": 1 })),
            &live,
        )
        .await
        {
            ResponsePayload::Result { result } => {
                assert_eq!(result["ok"], true);
                assert_eq!(result["text"], "hello from log mode");
            }
            ResponsePayload::Error { error } => panic!("zoom(0, 1) failed in fold mode: {error:?}"),
        }
        match call(
            &room.host,
            None,
            &meta_a,
            organ_req(
                OrganOperation::OrihonZoom,
                json!({ "id": 0, "n": 1, "rawOffset": 0 }),
            ),
            &live,
        )
        .await
        {
            ResponsePayload::Result { result } => {
                assert_eq!(result["ok"], true);
                assert_eq!(result["text"], "hello from log mode");
            }
            ResponsePayload::Error { error } => panic!("rawOffset zoom failed in fold mode: {error:?}"),
        }

        // Unknown unit id while in fold mode returns invalid_params (not orihon_not_live).
        match call(
            &room.host,
            None,
            &meta_a,
            organ_req(OrganOperation::OrihonDate, json!({ "id": 999 })),
            &live,
        )
        .await
        {
            ResponsePayload::Error { error } => assert_eq!(error.code, "invalid_params"),
            ResponsePayload::Result { result } => panic!("expected invalid_params, got {result}"),
        }

        // Another session still in log mode gets orihon_not_live even while units exist on disk.
        match call(
            &room.host,
            None,
            &meta_b,
            organ_req(OrganOperation::OrihonDate, json!({ "id": 0 })),
            &live,
        )
        .await
        {
            ResponsePayload::Error { error } => assert_eq!(error.code, "orihon_not_live"),
            ResponsePayload::Result { result } => panic!("expected orihon_not_live for log session-b, got {result}"),
        }

        // Switching session-a back to log mode immediately refuses date(0) / zoom(0, 1) with orihon_not_live.
        let log_res = call(
            &room.host,
            None,
            &meta_a,
            organ_req(OrganOperation::OrihonMode, json!({ "mode": "log" })),
            &live,
        )
        .await;
        assert!(matches!(log_res, ResponsePayload::Result { .. }));
        match call(
            &room.host,
            None,
            &meta_a,
            organ_req(OrganOperation::OrihonDate, json!({ "id": 0 })),
            &live,
        )
        .await
        {
            ResponsePayload::Error { error } => assert_eq!(error.code, "orihon_not_live"),
            ResponsePayload::Result { result } => panic!("expected orihon_not_live after leaving fold, got {result}"),
        }

        cancel.cancel();
        owner.await.expect("live owner stops cleanly");
    }
}
