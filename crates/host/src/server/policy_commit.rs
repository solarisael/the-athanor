use super::*;
use protocol::{RecallRequestedMode, RecallResolvedMode};
use tokio::sync::OwnedMutexGuard;
use tokio_util::task::task_tracker::TaskTrackerToken;

// The writer gate covers preparation, disk commit, publication and delta delivery.
// Runtime readers keep the last published checkpoint throughout the disk work.
struct Write<'a> {
    state: &'a AppState,
    store: &'a mut HostDurableStore,
    meta: &'a CommandMeta,
    current: Arc<PolicyCheckpoint>,
}

impl RuntimeState {
    // A raw file read is authoritative for inspection only if both ends saw
    // the same fully mirrored revision. Unknown fields still belong to the file.
    pub(super) fn mirrored_policy_version(&self) -> Option<u64> {
        (!self.policy_mirror_pending).then_some(self.policy.cursor.version)
    }

    pub(super) fn overlay_room_policy(&self, room: &mut Value, started_at: Option<u64>) {
        if !self.policy_mirror_pending && started_at == Some(self.policy.cursor.version) {
            return;
        }

        let published = json!(&self.policy.projection);
        match (&mut room["recallPolicy"], published) {
            (Value::Object(raw), Value::Object(fields)) => raw.extend(fields),
            (raw, published) => *raw = published,
        }
    }
}

// Register before waiting so a replacement room cannot overtake an admitted file writer.
pub(super) async fn room_writer(
    state: &AppState,
) -> Result<(TaskTrackerToken, OwnedMutexGuard<HostDurableStore>), Failure> {
    let token = state.tasks.token();

    if state.cancellation.is_cancelled() {
        return Err(Failure::new(FailureClass::Conflict, "room_closing", "the room is closing"));
    }

    Ok((token, state.policy_store.clone().lock_owned().await))
}

async fn write(
    state: &AppState,
    meta: CommandMeta,
    operation: impl FnOnce(&mut Write<'_>) -> Result<String, Failure> + Send + 'static,
) -> Responses {
    let result = async {
        let (token, mut store) = room_writer(state).await?;
        let current = state.runtime.lock().await.policy.clone();
        let owner = state.clone();
        let command = meta.clone();
        tokio::task::spawn_blocking(move || {
            let _token = token;
            let mut writer = Write {
                state: &owner,
                store: &mut store,
                meta: &command,
                current,
            };
            operation(&mut writer).unwrap_or_else(|failure| {
                serialize(&writer.outcome(RECALL_POLICY_COMMAND_FAILED, failure))
            })
        })
        .await
        .map_err(|error| Failure::new(FailureClass::Internal, "policy_store_failed", error.to_string()))
    }.await;

    let reply = match result {
        Ok(reply) => reply,
        Err(failure) => serialize(&outcome(state, &meta, RECALL_POLICY_COMMAND_FAILED, Some(failure)).await),
    };
    Responses { direct: vec![reply] }
}

pub(super) async fn resync(state: &AppState, meta: CommandMeta) -> Responses {
    write(state, meta, |writer| {
        writer.refresh_from_room()?;
        Ok(writer.snapshot())
    }).await
}

pub(super) async fn set_requested_mode(
    state: &AppState,
    meta: CommandMeta,
    base_version: u64,
    requested: RecallRequestedMode,
    hash: String,
) -> Responses {
    write(state, meta, move |writer| {
        if let Some(reply) = writer.replay(&hash) {
            return Ok(reply);
        }
        writer.refresh_from_room()?;
        let current = &writer.current;

        if base_version != current.cursor.version {
            let refusal = writer.outcome(RECALL_POLICY_COMMAND_REFUSED, Failure::new(
                FailureClass::Conflict,
                "stale_base_version",
                format!("stale base_version {base_version}; current version is {}", current.cursor.version),
            ));
            if let Err(error) = writer.store.save_receipt(writer.receipt(hash, refusal.clone())) {
                tracing::warn!(%error, "Recall policy refusal receipt was not persisted");
            }
            return Ok(serialize(&refusal));
        }

        let now = timestamp();
        if writer.meta.sender_session.trim().is_empty() {
            let previous = current.projection.clone();
            let next = apply_requested_mode(&current.projection, requested, now);
            return writer.commit(next.clone(), previous, next, current.sessions.clone(), hash, None, false);
        }

        let previous = current.state_for_session(&writer.meta.sender_session);
        let room_projection = current.projection.clone();
        let mut sessions = current.sessions.clone();
        let session = writer.session(&mut sessions);
        session.set_requested_mode(requested, now);
        let session_state = session.state();
        writer.commit(room_projection, previous, session_state, sessions, hash, None, false)
    }).await
}

pub(super) async fn judge(state: &AppState, meta: CommandMeta, mode: RecallResolvedMode) -> Responses {
    write(state, meta, move |writer| {
        let mut sessions = writer.current.sessions.clone();
        writer.session(&mut sessions).judge_mode(mode);
        writer.finish_pending()?;
        writer.store.save_sessions(&sessions).map_err(store_failed)?;
        writer.current = Arc::new(PolicyCheckpoint {
            projection: writer.current.projection.clone(),
            cursor: writer.current.cursor.clone(),
            sessions,
        });
        writer.state.runtime.blocking_lock().policy = writer.current.clone();
        Ok(writer.snapshot())
    }).await
}

pub(super) async fn change_session(
    state: &AppState,
    meta: CommandMeta,
    hash: String,
    mut compacted: Option<OwnedMutexGuard<context_session::ContextSession>>,
    change: impl FnOnce(&mut RecallPolicySession, RecallRequestedMode) -> Option<RecallPolicyDecision>
        + Send + 'static,
) -> Responses {
    write(state, meta, move |writer| {
        if let Some(reply) = writer.replay(&hash) {
            return Ok(reply);
        }
        if let Some(context) = &mut compacted {
            context_session::invalidate(writer.state, &writer.meta.sender_session, context)
                .map_err(|message| Failure::new(FailureClass::Configuration, "context_cache_failed", message))?;
        }

        let previous = writer.current.state_for_session(&writer.meta.sender_session);
        let mut sessions = writer.current.sessions.clone();
        let session = writer.session(&mut sessions);
        let decision = change(session, session.requested_mode());
        let session_state = session.projection(timestamp());
        let mut room_projection = session_state.clone();
        if !writer.meta.sender_session.trim().is_empty()
            && session_state.requested_mode != writer.current.projection.requested_mode
        {
            room_projection.requested_mode = writer.current.projection.requested_mode;
            room_projection.resolved_mode = writer.current.projection.resolved_mode;
            room_projection.resolution_reason = writer.current.projection.resolution_reason.clone();
        }
        writer.commit(room_projection, previous, session_state, sessions, hash, decision, compacted.is_some())
    }).await
}

impl Write<'_> {
    fn session<'a>(&self, sessions: &'a mut HashMap<String, RecallPolicySession>) -> &'a mut RecallPolicySession {
        sessions.entry(self.meta.sender_session.clone())
            .or_insert_with(|| RecallPolicySession::fresh(&self.current.projection))
    }

    fn outcome(&self, kind: &str, failure: Failure) -> CommandOutcomeEvent {
        policy_outcome(self.state, self.meta, kind, Some(failure), &self.current)
    }

    fn snapshot(&self) -> String {
        serialize(&snapshot(self.state, self.meta, &self.current))
    }

    fn receipt(&self, hash: String, outcome: CommandOutcomeEvent) -> DurableReceipt {
        DurableReceipt {
            idempotency_key: self.meta.idempotency_key.clone(),
            body_hash: hash,
            outcome,
            stored_at: timestamp(),
        }
    }

    fn replay(&self, hash: &str) -> Option<String> {
        let receipt = self.store.receipt(&self.meta.idempotency_key)?;
        if receipt.body_hash == hash {
            return Some(serialize(&receipt.outcome));
        }
        Some(serialize(&self.outcome(RECALL_POLICY_COMMAND_REFUSED, Failure::new(
            FailureClass::Conflict, "idempotency_key_reused",
            "idempotency_key was already used for a different command body",
        ))))
    }

    fn refresh_from_room(&mut self) -> Result<(), Failure> {
        self.finish_pending()?;
        let projection = self.state.room_store.load().map_err(|message| {
            Failure::new(FailureClass::Configuration, "room_state_unavailable", message)
        })?;
        let hash = state_hash(&projection).map_err(cursor_failed)?;

        if hash != self.current.cursor.state_hash {
            let cursor = self.current.cursor.advance(hash).map_err(cursor_failed)?;
            let sessions = HashMap::from([(
                self.state.config.session.clone(),
                RecallPolicySession::fresh(&projection),
            )]);
            let checkpoint = PolicyCheckpoint { projection, cursor, sessions };
            self.persist(checkpoint, None, false)?;
        }
        Ok(())
    }

    fn finish_pending(&self) -> Result<(), Failure> {
        if self.store.finish_pending(&self.state.room_store).map_err(store_failed)? {
            self.state.runtime.blocking_lock().policy_mirror_pending = false;
        }
        Ok(())
    }

    // A successful journal replacement owns the new version even if the
    // first mirror fails. No mirror can expose it before the room publishes it.
    fn persist(
        &mut self,
        checkpoint: PolicyCheckpoint,
        receipt: Option<DurableReceipt>,
        clear_viewport: bool,
    ) -> Result<(), Failure> {
        let room = &self.state.room_store;
        let checkpoint = self.store.record_policy(room, checkpoint, receipt).map_err(store_failed)?;
        self.current = Arc::new(checkpoint);
        {
            let mut runtime = self.state.runtime.blocking_lock();
            runtime.policy = self.current.clone();
            runtime.policy_mirror_pending = true;
            if clear_viewport {
                runtime.viewport_sessions.remove(&self.meta.sender_session);
            }
        }

        match self.store.materialize_committed(room, &self.current) {
            Ok(()) => self.state.runtime.blocking_lock().policy_mirror_pending = false,
            Err(error) => tracing::warn!(%error, "Recall policy committed; checkpoint recovery is pending"),
        }
        Ok(())
    }

    fn commit(
        &mut self,
        room_projection: RecallPolicyState,
        previous_state: RecallPolicyState,
        session_state: RecallPolicyState,
        sessions: HashMap<String, RecallPolicySession>,
        hash: String,
        decision: Option<RecallPolicyDecision>,
        clear_viewport: bool,
    ) -> Result<String, Failure> {
        let base_version = self.current.cursor.version;
        let mutations = RecallPolicyMutation::between(&previous_state, &session_state);
        let next_hash = state_hash(&room_projection).map_err(cursor_failed)?;
        let cursor = self.current.cursor.advance(next_hash.clone()).map_err(cursor_failed)?;
        let next_version = cursor.version;
        let next_sequence = cursor.sequence;
        let state = self.state;
        let command = self.meta;
        let meta = |kind, hash| event_meta(
            state, Some(command), &command.message_id, &command.idempotency_key,
            kind, next_sequence, hash, new_id(),
        );
        let accepted = CommandOutcomeEvent {
            meta: meta(RECALL_POLICY_COMMAND_ACCEPTED, next_hash.clone()),
            failure: None,
            version: next_version,
            state: Some(session_state),
            decision,
        };
        let checkpoint = PolicyCheckpoint { projection: room_projection, cursor, sessions };
        let receipt = self.receipt(hash, accepted.clone());
        self.finish_pending()?;
        self.persist(checkpoint, Some(receipt), clear_viewport)?;
        let delta_meta = meta(RECALL_POLICY_DELTA, next_hash);

        if accepted.decision.is_some() {
            record_point(self.state.insula_binding.as_ref(), "host", "host", "recall_policy_decide",
                OutcomeClass::Ok, None, Some((RECALL_POLICY_COMMAND_ACCEPTED, &accepted.meta.event_id)));
        }
        let delta = DeltaEvent {
            delta_id: delta_meta.event_id.clone(),
            meta: delta_meta,
            base_version,
            next_version,
            source_event_ids: vec![accepted.meta.event_id.clone()],
            mutations,
            coalesce_key: "recall_policy".into(),
        };
        let _ = self.state.deltas.send(serialize(&delta));
        Ok(serialize(&accepted))
    }
}

fn store_failed(message: String) -> Failure {
    Failure::new(FailureClass::Configuration, "policy_store_failed", message)
}

fn cursor_failed(message: String) -> Failure {
    Failure::new(FailureClass::Internal, "projection_cursor_failed", message)
}
