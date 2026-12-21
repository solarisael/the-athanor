mod giga;
pub(crate) mod orihon;
mod worker_lifecycle;

#[cfg(test)]
mod canon_tests;
pub(crate) use giga::{GigaRoomWorker, capture as capture_giga, serve as serve_giga};

use crate::{HostConfig, failure_map};
use akasha::insula_writer::{end_span, start_span};
use akasha::native::{self, ProtocolRequest};
use akasha::{AppError, Config, TrustedBinding};
use protocol::organ::{OrganOperation, OrganRequest};
use protocol::{
    CommandMeta, Failure, FailureClass, RequestEnvelope, ResponseEnvelope, ResponsePayload,
};
use serde_json::{Map, Value};
use sqlx::PgPool;
use tokio::sync::Mutex;

pub(crate) fn substrate_config(host: &HostConfig) -> Result<Config, AppError> {
    let database_url = host
        .database_url
        .as_deref()
        .ok_or_else(|| AppError::Config("this Host room does not enable AKASHA".into()))?;
    let mut config = Config::for_database(database_url)?;
    config.nats_url = host.nats_url.clone();
    config.giga_source_room = Some(host.room.clone());
    config.giga_source_ledger_dir = Some(hearth::conversation::source_ledger_directory_path(
        &host.room_dir,
    ));
    Ok(config)
}

pub(crate) async fn call(
    host: &HostConfig,
    pool: Option<&PgPool>,
    meta: &CommandMeta,
    mut request: OrganRequest,
    giga_worker: &Mutex<GigaRoomWorker>,
    live: &orihon::live::Room,
) -> Result<Value, Failure> {
    let method = request.operation.method();
    let bound = bound_host_config(host, meta)?;
    let host = &bound;
    if matches!(
        request.operation,
        OrganOperation::Orihon
            | OrganOperation::Unfold
            | OrganOperation::OrihonCapture
            | OrganOperation::OrihonMode
            | OrganOperation::OrihonTurn
            | OrganOperation::OrihonZoom
            | OrganOperation::OrihonDate
    ) {
        return into_result(orihon::call(host, pool, meta, request, live).await, &method);
    }
    if request.operation == OrganOperation::GigaSetEnablement {
        if request.target_scope != protocol::organ::OrganTargetScope::Room {
            return Err(Failure::new(
                FailureClass::InputRefused,
                "invalid_params",
                "invalid parameters: GIGA enablement is bound to one room",
            ));
        }
        let credential = match request.params.remove("credential") {
            Some(Value::String(value)) if !value.is_empty() => Some(value),
            None | Some(Value::Null) => None,
            _ => {
                return Err(Failure::new(
                    FailureClass::InputRefused,
                    "invalid_params",
                    "invalid parameters: invalid GIGA credential",
                ));
            }
        };
        let enablement =
            serde_json::from_value::<akasha::GigaEnablement>(Value::Object(request.params))
                .map_err(|error| {
                    Failure::new(
                        FailureClass::InputRefused,
                        "invalid_params",
                        format!("invalid parameters: {error}"),
                    )
                })?;
        return giga_worker
            .lock()
            .await
            .set_enablement(host, pool, enablement, credential)
            .await
            .map_err(|error| {
                failure_map::from_error_body(error.protocol_error_body(&method)).op(&method)
            });
    }
    let request = bound_request(host, meta, request)?;
    // Vault mode keeps worker lifecycle state in the Host runtime journal.
    // With AKASHA enabled the request goes native; there is no fallback
    // between stores in either direction.
    let request = match request {
        ProtocolRequest::WorkerLifecycle(call) if !host.akasha_enabled() => {
            return into_result(worker_lifecycle::call(host, call), &method);
        }
        request => request,
    };
    execute_native(host, pool, meta, request, giga_worker).await
}

async fn execute_native(
    host: &HostConfig,
    pool: Option<&PgPool>,
    meta: &CommandMeta,
    request: ProtocolRequest,
    giga_worker: &Mutex<GigaRoomWorker>,
) -> Result<Value, Failure> {
    let method = native::operation_name(&request);
    let health = matches!(&request, ProtocolRequest::SubstrateHealth(_));
    let binding = TrustedBinding {
        house_id: host.house_id.clone(),
        room: host.room.clone(),
        spirit: host.spirit.clone(),
        session_id: meta.sender_session.clone(),
    };
    let config = native::needs_runtime(&request).then(|| substrate_config(host));
    let (runtime, mut failure) = match (config.as_ref(), pool) {
        (Some(Ok(config)), Some(pool)) => (Some((config, pool)), None),
        (None, _) => (None, None),
        _ => (
            None,
            Some(AppError::Config(
                "the Host native runtime is unavailable".into(),
            )),
        ),
    };
    if let Some(Err(error)) = config.as_ref() {
        return Err(Failure::new(
            FailureClass::Configuration,
            "configuration",
            error.to_string(),
        ));
    }
    if let Some((_, pool)) = runtime {
        failure = Config::validate_pool(pool).await.err();
    }
    let span = start_span(
        &binding,
        native::INSULA_COMPONENT,
        native::INSULA_LAYER,
        native::operation_name(&request),
    );
    let services = native::NativeServices {
        health_config: health.then(|| substrate_config(host)),
        nats_auth: Some(host.nats_auth.as_ref()),
        giga_enablement: if matches!(&request, ProtocolRequest::GigaHealth(_)) {
            Some(giga_worker.lock().await.enablement())
        } else {
            None
        },
    };
    match native::execute_service(
        meta.message_id.clone(),
        request,
        runtime,
        failure,
        span.as_ref(),
        services,
    )
    .await
    {
        Ok(dispatched) => {
            end_span(span, dispatched.outcome, dispatched.error_class);
            match serde_json::from_str::<ResponseEnvelope<Value>>(&dispatched.json) {
                Ok(mut response) => {
                    if health {
                        if let ResponsePayload::Result { result } = &mut response.payload {
                            result
                                .as_object_mut()
                                .expect("native health is an object")
                                .insert("configured".into(), Value::Bool(host.akasha_enabled()));
                        }
                    }
                    into_result(response.payload, method)
                }
                Err(_) => Err(unknown_outcome(method)),
            }
        }
        Err(_) => {
            end_span(
                span,
                akasha::OutcomeClass::Error,
                Some("response_serialization"),
            );
            Err(unknown_outcome(method))
        }
    }
}

fn bound_host_config(host: &HostConfig, meta: &CommandMeta) -> Result<HostConfig, Failure> {
    let store = crate::store::RoomStateStore::new(host.room_state_path(), host.room.clone());
    let spirit = store.embodied_spirit(&host.spirit).map_err(|error| {
        Failure::new(
            FailureClass::Configuration,
            "configuration",
            format!("configuration error: {error}"),
        )
    })?;
    if meta.house_id != host.house_id
        || meta.sender_room != host.room
        || meta.sender_spirit != spirit
        || meta.sender_session.trim().is_empty()
    {
        return Err(Failure::new(
            FailureClass::NotPermitted,
            "foreign_organ_binding",
            "organ calls require this Host room's current identity",
        ));
    }
    let mut bound = host.clone();
    bound.spirit = spirit;
    Ok(bound)
}

// Both helpers track their caller, so the hop names the line in this file that
// met the failure, not the helper.
#[track_caller]
fn into_result(payload: ResponsePayload<Value>, method: &str) -> Result<Value, Failure> {
    match payload {
        ResponsePayload::Result { result } => Ok(result),
        ResponsePayload::Error { error } => Err(failure_map::from_error_body(error).op(method)),
    }
}

#[track_caller]
fn unknown_outcome(method: &str) -> Failure {
    Failure::new(
        FailureClass::OutcomeUnknown,
        "outcome_unknown",
        format!("native {method} completed without a usable response; reconcile before retry"),
    )
    .op(method)
    .details(serde_json::json!({
        "execution": {"request_dispatched": true, "write_outcome": "unknown", "retry": "reconcile_first"}
    }))
}

fn bound_request(
    host: &HostConfig,
    meta: &CommandMeta,
    request: OrganRequest,
) -> Result<ProtocolRequest, Failure> {
    let mut params = request.params;
    let project_memory = request.operation == OrganOperation::Remember
        && params.get("kind").and_then(Value::as_str) == Some("memory")
        && params.contains_key("project");
    if project_memory {
        let project = params
            .get("project")
            .and_then(Value::as_str)
            .filter(|key| {
                key.len() <= 80
                    && key.bytes().all(|byte| {
                        byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
                    })
                    && key
                        .as_bytes()
                        .first()
                        .is_some_and(u8::is_ascii_alphanumeric)
                    && key.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric)
                    && !key.contains("--")
            })
            .ok_or_else(|| {
                Failure::new(
                    FailureClass::InputRefused,
                    "invalid_params",
                    "invalid parameters: project memory requires a stable lowercase project key",
                )
            })?;
        let project_thread = Value::String(format!("project:{project}"));
        params.remove("project");
        let threads = params
            .entry("threads")
            .or_insert_with(|| Value::Array(Vec::new()));
        let threads = threads.as_array_mut().ok_or_else(|| {
            Failure::new(
                FailureClass::InputRefused,
                "invalid_params",
                "invalid parameters: project memory threads must be an array",
            )
        })?;
        if !threads.contains(&project_thread) {
            threads.push(project_thread);
        }
    }
    if request.target_scope == protocol::organ::OrganTargetScope::House
        && !matches!(
            request.operation,
            OrganOperation::CanonRead
                | OrganOperation::CanonWrite
                | OrganOperation::Remember
                | OrganOperation::MemoryThreadJoin
                | OrganOperation::MemoryThreadLeave
                | OrganOperation::MemoryAmend
                | OrganOperation::SpellList
                | OrganOperation::SpellUpsert
                | OrganOperation::SpellTierChainsResolve
                | OrganOperation::SpellTierChainUpsert
        )
    {
        return Err(Failure::new(
            FailureClass::InputRefused,
            "invalid_params",
            "invalid parameters: House target scope is not allowed for this operation",
        ));
    }
    for key in [
        "room",
        "room_dir",
        "roomDir",
        "spirit",
        "session",
        "houseId",
        "house_id",
        "requesterRoom",
        "requesterSpirit",
        "requesterSession",
        "successorSession",
        "operator",
    ] {
        if params.contains_key(key) {
            return Err(Failure::new(
                FailureClass::InputRefused,
                "invalid_params",
                format!("invalid parameters: {key} belongs to the Host binding, not organ params"),
            ));
        }
    }
    bind_identity(host, meta, request.operation, &mut params)?;
    if project_memory || request.target_scope == protocol::organ::OrganTargetScope::House {
        put(&mut params, "room", "house");
    }
    let request = native::decode_envelope(RequestEnvelope {
        protocol: protocol::PROTOCOL_VERSION,
        id: meta.message_id.clone(),
        method: request.operation.method(),
        params: Value::Object(params),
    })
    .1
    .map_err(|error| failure_map::from_error_body(error.into()))?;
    match request {
        ProtocolRequest::Recall(recall) if !host.akasha_enabled() => {
            Ok(ProtocolRequest::VaultRecall(protocol::VaultRecallParams {
                room: host.room.clone(),
                room_dir: host.room_dir.to_string_lossy().into_owned(),
                query: recall.query().to_owned(),
                limit: if recall.projection().is_manual() {
                    std::num::NonZeroU32::new(recall.semantic_top_k().max(recall.content_top_k()))
                } else {
                    None
                },
            }))
        }
        request => Ok(request),
    }
}

fn put(params: &mut Map<String, Value>, key: &str, value: &str) {
    params.insert(key.into(), Value::String(value.into()));
}

fn bind_identity(
    host: &HostConfig,
    meta: &CommandMeta,
    operation: OrganOperation,
    params: &mut Map<String, Value>,
) -> Result<(), Failure> {
    use OrganOperation::*;
    match operation {
        DesignDocumentQuery
        | DesignDocumentWrite
        | SubstrateHealth
        | SpellEvalRecord
        | SpellEvalLatest => {}
        LessonUpdate | LessonDelete => put(params, "room", &host.room),
        RestartRequest | RestartStatus | RestartTransition | RestartVerify => {
            return bind_restart(host, meta, operation, params);
        }
        _ => put(params, "room", &host.room),
    }
    match operation {
        HallwayCreate | HallwayJoin | HallwayPost | HallwayRead | HallwayInbox
        | HallwayKnockPolicy | HallwayKnock | QuestPost | QuestBoard | QuestClaim | QuestReport
        | QuestEvidence => {
            put(params, "spirit", &host.spirit);
            put(params, "session", &meta.sender_session);
        }
        LessonTriggerMatch | LessonTriggerRecord => put(params, "session", &meta.sender_session),
        WorkerLifecycle => {
            put(params, "spirit", &host.spirit);
            put(params, "session", &meta.sender_session);
            put(params, "houseId", &host.house_id);
        }
        VaultRecall => put(params, "room_dir", &host.room_dir.to_string_lossy()),
        _ => {}
    }
    // The Host names the reader for recall, canon, and entity resolution, and
    // the writer for canon and memories. Lessons stay off the operator axis.
    // Thread joins, leaves, and amendments are memory writes.
    let memory_write = matches!(
        operation,
        MemoryThreadJoin | MemoryThreadLeave | MemoryAmend
    ) || (operation == Remember
        && params.get("kind").and_then(Value::as_str) == Some("memory"));
    if let Some(operator) = &host.operator
        && (matches!(operation, Recall | CanonRead | CanonWrite | EntityResolve) || memory_write)
    {
        put(params, "operator", operator);
    }
    let draft = operation == QuestPost
        && matches!(
            params.get("action").and_then(Value::as_str),
            Some("goalDraft" | "draft")
        );
    if operation == QuestBoard || draft {
        put(params, "houseId", &host.house_id);
    }
    Ok(())
}

fn bind_restart(
    host: &HostConfig,
    meta: &CommandMeta,
    operation: OrganOperation,
    params: &mut Map<String, Value>,
) -> Result<(), Failure> {
    use OrganOperation::*;
    match operation {
        RestartRequest => {
            put(params, "requesterRoom", &host.room);
            put(params, "requesterSpirit", &host.spirit);
            put(params, "requesterSession", &meta.sender_session);
        }
        RestartStatus => {}
        RestartVerify => {
            put(params, "room", &host.room);
            put(params, "spirit", &host.spirit);
            put(params, "successorSession", &meta.sender_session);
        }
        RestartTransition => {
            if params.get("to").and_then(Value::as_str) != Some("exiting") {
                return Err(Failure::new(
                    FailureClass::InputRefused,
                    "invalid_params",
                    "invalid parameters: the adapter may request only the exiting restart transition",
                ));
            }
            put(params, "requesterSession", &meta.sender_session);
        }
        _ => unreachable!(),
    }
    Ok(())
}
