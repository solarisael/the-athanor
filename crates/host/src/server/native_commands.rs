use super::portable::InactiveConversation;
use super::*;
use protocol::{
    Failure, FailureClass, JUDGMENT_RESULT, LIFECYCLE_RESULT, ORGAN_RESULT, ROOM_STATE_RESULT,
};

pub(super) async fn room(state: &AppState, meta: CommandMeta, request: Value) -> Responses {
    let result = async {
        let request = serde_json::from_value(request).map_err(|error| {
            Failure::new(
                FailureClass::InputRefused,
                "invalid_room_request",
                format!("invalid room request: {error}"),
            )
        })?;

        // A room patch and a policy mirror both replace the room file. Take their
        // shared writer before the identity fence; a reader needs only the fence.
        let _writer = match request {
            crate::room_state::RoomStateRequest::Read => None,
            _ => Some(policy_commit::room_writer(state).await?),
        };
        let runtime = state.runtime.lock().await;
        let mut room = crate::room_state::execute(
            &state.room_store,
            &state.config.room_dir,
            &state.config.spirit,
            request,
        )?;
        runtime.overlay_room_policy(&mut room, runtime.mirrored_policy_version());
        Ok((room, runtime.policy.cursor.sequence))
    }.await;
    match result {
        Ok((room, sequence)) => response_at(state, &meta, ROOM_STATE_RESULT, json!({ "result": room }), sequence),
        Err(failure) => result_response(state, meta, ROOM_STATE_RESULT, Err(failure)).await,
    }
}

pub(super) async fn judgment(state: &AppState, meta: CommandMeta, request: Value) -> Responses {
    let result = match serde_json::from_value(request) {
        Ok(request) => {
            crate::judgment::execute(
                &state.config.room_dir,
                state.config.house_dir.as_deref(),
                &state.config.room,
                request,
            )
            .await
        }
        Err(_) => Err(Failure::new(
            FailureClass::InputRefused,
            "invalid_judgment_request",
            "invalid judgment request",
        )),
    };
    result_response(state, meta, JUDGMENT_RESULT, result).await
}

pub(super) async fn lifecycle(state: &AppState, meta: CommandMeta, request: Value) -> Responses {
    let result = match serde_json::from_value(request) {
        Ok(request) => {
            if let crate::lifecycle::LifecycleRequest::ChatNext { instance_id } = &request
                && let Err(owner) = state
                    .portable
                    .lock()
                    .await
                    .chat_recipient(instance_id.as_deref())
            {
                // Two attached sessions must never both answer one room turn.
                let result = Ok(json!({ "next": null, "deliveryOwner": owner }));
                return result_response(state, meta, LIFECYCLE_RESULT, result).await;
            }
            let messages = if matches!(
                &request,
                crate::lifecycle::LifecycleRequest::ChatNext { .. }
            ) {
                state.chat.lock().await.snapshot()
            } else {
                Vec::new()
            };
            crate::lifecycle::execute(request, &messages)
        }
        Err(error) => Err(Failure::new(
            FailureClass::InputRefused,
            "invalid_lifecycle_request",
            format!("invalid lifecycle request: {error}"),
        )),
    };
    result_response(state, meta, LIFECYCLE_RESULT, result).await
}

pub(super) async fn organ(
    state: &AppState,
    meta: CommandMeta,
    request: protocol::organ::OrganRequest,
) -> Responses {
    // A task child's view needs no registered conversation: its worker lineage is verified.
    let needs_session = match request.operation {
        protocol::organ::OrganOperation::OrihonMode
        | protocol::organ::OrganOperation::OrihonCapture => true,
        protocol::organ::OrganOperation::OrihonTurn => {
            request.params.get("purpose").and_then(Value::as_str) != Some("subagent")
        }
        _ => false,
    };

    if needs_session {
        let session = &meta.sender_session;
        let admission = state
            .portable
            .lock()
            .await
            .require_live_conversation(session, chrono::Utc::now());

        if let Err(why) = admission {
            let reason = match why {
                InactiveConversation::LeaseExpired => "a matching lease expired",
                InactiveConversation::ProcessExited => "a matching process exited",
                InactiveConversation::Retired => "a matching attachment was retired",
                InactiveConversation::Unknown => {
                    "the Host has no matching attachment in its current registry or retained history"
                }
            };
            let failure = Failure::new(
                FailureClass::Conflict,
                "invalid_params",
                format!("Orihon requires an active registration for conversation {session:?}: {reason}"),
            )
            .details(json!({ "conversation_id": session, "registration": why }));

            return response(state, &meta, ORGAN_RESULT, json!({ "failure": failure })).await;
        }
    }

    let payload = match crate::organ::call(
        &state.config,
        state.hallway_pool.as_ref(),
        &meta,
        request,
        &state.giga,
        &state.orihon,
    )
    .await
    {
        Ok(result) => json!({ "result": result }),
        Err(failure) => json!({ "failure": failure }),
    };
    response(state, &meta, ORGAN_RESULT, payload).await
}

async fn result_response(
    state: &AppState,
    meta: CommandMeta,
    kind: &str,
    result: Result<Value, Failure>,
) -> Responses {
    match result {
        Ok(result) => response(state, &meta, kind, json!({ "result": result })).await,
        Err(failure) => {
            let failed = format!("athanor.{}.command_failed", meta.projection_id);
            response(state, &meta, &failed, json!({ "failure": failure })).await
        }
    }
}

async fn response(state: &AppState, meta: &CommandMeta, kind: &str, payload: Value) -> Responses {
    let sequence = state.runtime.lock().await.policy.cursor.sequence;
    response_at(state, meta, kind, payload, sequence)
}

fn response_at(state: &AppState, meta: &CommandMeta, kind: &str, payload: Value, sequence: u64) -> Responses {
    let mut event = serde_json::to_value(event_meta_for_projection(
        state,
        Some(meta),
        &meta.message_id,
        &meta.idempotency_key,
        kind,
        &meta.projection_id,
        sequence,
        body_hash(&payload).expect("native payload hashes"),
        new_id(),
    ))
    .expect("native event metadata serializes");
    event
        .as_object_mut()
        .expect("event metadata is an object")
        .extend(
            payload
                .as_object()
                .expect("native payload is an object")
                .clone(),
        );
    Responses {
        direct: vec![serialize(&event)],
    }
}
