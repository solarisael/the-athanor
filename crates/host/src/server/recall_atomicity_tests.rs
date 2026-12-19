use super::*;
use crate::config::KnockAutonomy;
use crate::store::{ProjectionCursor, atomic_json_write};
use std::fs;
use std::path::{Path, PathBuf};

const MANUAL_SPIRIT_BODY: &str = "# Fixture\n\nKeep this manually authored 𝔽₂ body.\n";

struct Fixture {
    root: PathBuf,
    config: HostConfig,
    room_root: Value,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("athanor-recall-atomicity-{}", new_id()));
        let config = HostConfig {
            bind: "127.0.0.1:0".parse().unwrap(),
            bearer_token: "test-token".into(),
            room_dir: root.join("room"),
            state_dir: root.join("state"),
            house_dir: None,
            house_id: "test-house".into(),
            room: "atomicity-test".into(),
            spirit: "Fixture".into(),
            session: "host-session".into(),
            database_url: None,
            nats_url: None,
            nats_auth: None,
            knock_autonomy: KnockAutonomy::Off,
            operator: None,
        };
        let room_root = json!({
            "room": config.room,
            "operator": "Fixture operator",
            "agentName": "Fixture agent",
            "embodiedSpirit": config.spirit,
            "unrelated": {"nested": ["preserve", "𝔽₂"], "enabled": true},
            "recallPolicy": {
                "requestedMode": "auto",
                "resolvedMode": "conversation",
                "activeProject": null,
                "resolutionReason": "fixture",
                "lastRefreshReason": null,
                "lastRefreshAt": null,
                "workingSetEntries": 0,
                "recoveryPending": true,
                "recoveryTerms": ["𝔽₂", "naïve"],
                "degraded": null,
                "updatedAt": null,
                "extension": {"owner": "not-recall", "values": [3, 8]}
            }
        });
        atomic_json_write(&config.room_state_path(), &room_root).unwrap();
        fs::write(config.room_dir.join("active_spirit.md"), MANUAL_SPIRIT_BODY).unwrap();

        Self {
            root,
            config,
            room_root,
        }
    }

    fn open(&self) -> Host {
        self.try_open().expect("open only the temporary Host store")
    }

    fn try_open(&self) -> Result<Host, String> {
        Host::new(
            self.config.clone(),
            None,
            CancellationToken::new(),
            TaskTracker::new(),
        )
    }

    fn command(&self, kind: &str, key: &str, session: &str, payload: Value) -> Value {
        let mut command = json!({
            "schema_version": HOST_SCHEMA_VERSION,
            "message_id": key,
            "house_id": self.config.house_id,
            "sender_room": self.config.room,
            "sender_spirit": self.config.spirit,
            "sender_session": session,
            "recipient": HOST_RECIPIENT,
            "command_or_event_type": kind,
            "correlation_id": key,
            "causation_id": "",
            "reply_target": session,
            "idempotency_key": key,
            "source_record_refs": [],
            "scope": self.config.scope(),
            "visibility": "operator",
            "authority_class": "room_state",
            "created_at": timestamp(),
            "expires_at": "2099-01-01T00:00:00Z",
            "max_hops": 1,
            "projection_id": RECALL_POLICY_PROJECTION_ID
        });
        command
            .as_object_mut()
            .unwrap()
            .extend(payload.as_object().unwrap().clone());

        command
    }

    fn completion(&self, key: &str, session: &str, entries: u64) -> Value {
        self.command(
            protocol::RECALL_POLICY_COMPLETE_REFRESH,
            key,
            session,
            json!({"refresh": {
                "query_terms": ["𝔽₂", "naïve"],
                "refresh_reason": "explicit-lookup",
                "entries": entries,
                "has_working_set": true,
                "warning": null
            }}),
        )
    }

    async fn seed(&self, host: &Host) {
        let mut deltas = host.state.deltas.subscribe();
        for (key, session, entries) in [("seed-alpha", "alpha", 3), ("seed-beta", "beta", 5)] {
            let command = self.completion(key, session, entries);
            let response = process_text(&host.state, &command.to_string()).await;
            let accepted = outcome_event(&response);

            assert_eq!(
                accepted.meta.command_or_event_type,
                RECALL_POLICY_COMMAND_ACCEPTED
            );
            assert_eq!(accepted.state.unwrap().working_set_entries, entries);
            assert!(
                deltas.try_recv().is_ok(),
                "the healthy write must publish its delta"
            );
        }
    }

    fn assert_room_fields(&self, host: &Host) {
        let mut actual = host.state.room_store.read_root().unwrap();
        let mut original = self.room_root.clone();
        assert_eq!(
            actual["recallPolicy"]["extension"],
            original["recallPolicy"]["extension"]
        );

        for root in [&mut actual, &mut original] {
            root.as_object_mut().unwrap().remove("recallPolicy");
            root.as_object_mut().unwrap().remove("lastUpdatedAt");
        }

        assert_eq!(
            actual, original,
            "Recall must preserve unrelated room fields"
        );
        assert_eq!(
            fs::read_to_string(self.config.room_dir.join("active_spirit.md")).unwrap(),
            MANUAL_SPIRIT_BODY,
        );
    }

    fn checkpoint_bytes(&self) -> Vec<(PathBuf, Vec<u8>)> {
        [
            self.config.room_state_path(),
            self.config.state_dir.join("recall-policy-sessions.json"),
            self.config.state_dir.join("recall-policy-cursor.json"),
            self.config.state_dir.join("recall-policy-receipts.json"),
        ]
        .into_iter()
        .map(|path| {
            let bytes = fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).expect("remove only this test's temporary files");
    }
}

struct BlockedFile {
    path: PathBuf,
    saved: PathBuf,
}

impl BlockedFile {
    fn new(path: PathBuf) -> Self {
        let saved = path.with_extension("hardening-saved");
        fs::rename(&path, &saved).expect("preserve the existing checkpoint");
        fs::create_dir(&path).expect("a directory must block atomic file replacement");

        Self { path, saved }
    }
}

impl Drop for BlockedFile {
    fn drop(&mut self) {
        fs::remove_dir(&self.path).expect("remove only the injected directory");
        fs::rename(&self.saved, &self.path).expect("restore the untouched checkpoint");
    }
}

#[derive(Debug, Eq, PartialEq)]
struct ObservedPolicy {
    projection: RecallPolicyState,
    cursor: ProjectionCursor,
    sessions: HashMap<String, RecallPolicySession>,
}

async fn observe(host: &Host) -> ObservedPolicy {
    let runtime = host.state.runtime.lock().await;

    ObservedPolicy {
        projection: runtime.policy.projection.clone(),
        cursor: runtime.policy.cursor.clone(),
        sessions: runtime.policy.sessions.clone(),
    }
}

fn assert_no_delta(deltas: &mut broadcast::Receiver<String>) {
    assert_eq!(deltas.try_recv(), Err(broadcast::error::TryRecvError::Empty));
}

fn outcome_event(response: &Responses) -> CommandOutcomeEvent {
    assert_eq!(response.direct.len(), 1);

    serde_json::from_str(&response.direct[0]).expect("a real Host command outcome")
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

async fn finish_replay(
    fixture: &Fixture,
    host: Host,
    command: &Value,
    before: &ObservedPolicy,
    first: &Responses,
) {
    let first = outcome_event(first);
    let host = if first.meta.command_or_event_type == RECALL_POLICY_COMMAND_FAILED {
        assert_eq!(
            observe(&host).await,
            *before,
            "FAILED must not publish a partial commit"
        );
        let expected_state = command["sender_session"]
            .as_str()
            .and_then(|session| before.sessions.get(session))
            .map(RecallPolicySession::state)
            .unwrap_or_else(|| before.projection.clone());

        assert_eq!(first.state.as_ref(), Some(&expected_state));
        assert_eq!(first.version, before.cursor.version);
        assert_eq!(first.meta.sequence, before.cursor.sequence);
        assert_eq!(first.meta.state_hash, before.cursor.state_hash);
        drop(host);
        let reopened = fixture.open();
        assert_eq!(
            observe(&reopened).await,
            *before,
            "a rejected commit must stay rejected on reopen"
        );
        reopened
    } else {
        assert_eq!(
            first.meta.command_or_event_type,
            RECALL_POLICY_COMMAND_ACCEPTED
        );
        host
    };
    let response = process_text(&host.state, &command.to_string()).await;
    let accepted = outcome_event(&response);
    let committed = observe(&host).await;

    assert_eq!(
        accepted.meta.command_or_event_type,
        RECALL_POLICY_COMMAND_ACCEPTED
    );
    assert_eq!(accepted.version, before.cursor.version + 1);
    assert_eq!(accepted.meta.sequence, before.cursor.sequence + 1);
    assert_eq!(committed.projection.working_set_entries, 9);
    assert_eq!(
        committed.sessions["alpha"]
            .projection(String::new())
            .working_set_entries,
        9
    );
    assert_eq!(committed.sessions["beta"], before.sessions["beta"]);
    assert_eq!(host.state.room_store.load().unwrap(), committed.projection);
    fixture.assert_room_fields(&host);
    drop(host);

    let reopened = fixture.open();
    let mut deltas = reopened.state.deltas.subscribe();
    assert_eq!(
        observe(&reopened).await,
        committed,
        "all policy state must reopen together"
    );
    let replay = process_text(&reopened.state, &command.to_string()).await;

    assert_eq!(
        replay.direct, response.direct,
        "the accepted receipt must replay byte-for-byte after reopen"
    );
    assert_no_delta(&mut deltas);
    assert_eq!(
        observe(&reopened).await,
        committed,
        "a replay must not advance the cursor or session"
    );
    fixture.assert_room_fields(&reopened);
}

#[tokio::test]
async fn hardening_recall_room_write_refusal_keeps_the_admitted_session() {
    let fixture = Fixture::new();
    let host = fixture.open();
    fixture.seed(&host).await;
    let before = observe(&host).await;
    let command = fixture.completion("room-unavailable", "alpha", 9);
    let parsed = parse_client_command(command.clone()).unwrap();
    validate_command(&host.state, &parsed).unwrap();
    let hash = semantic_command_hash(&command).unwrap();

    // Admission precedes a room file becoming unavailable to write_policy.
    let blocked = BlockedFile::new(fixture.config.room_state_path());
    let mut deltas = host.state.deltas.subscribe();
    let response = execute_command(&host.state, parsed, hash).await;
    let failed = outcome_event(&response);
    let after = observe(&host).await;
    drop(blocked);

    assert_eq!(
        failed.meta.command_or_event_type,
        RECALL_POLICY_COMMAND_FAILED
    );
    assert_no_delta(&mut deltas);
    assert_eq!(
        after.sessions, before.sessions,
        "room write refusal must not consume the caller's session state"
    );
    finish_replay(&fixture, host, &command, &before, &response).await;
}

#[tokio::test]
async fn hardening_recall_session_checkpoint_failure_is_not_a_partial_commit() {
    let fixture = Fixture::new();
    let host = fixture.open();
    fixture.seed(&host).await;
    let before = observe(&host).await;
    let command = fixture.completion("session-checkpoint", "alpha", 9);
    let blocked = BlockedFile::new(fixture.config.state_dir.join("recall-policy-sessions.json"));
    let mut deltas = host.state.deltas.subscribe();
    let response = process_text(&host.state, &command.to_string()).await;
    let event = outcome_event(&response);
    let after = observe(&host).await;
    drop(blocked);

    if event.meta.command_or_event_type == RECALL_POLICY_COMMAND_FAILED {
        assert_no_delta(&mut deltas);
        assert_eq!(
            after.sessions, before.sessions,
            "a failed checkpoint must not publish the new working set"
        );
    }

    finish_replay(&fixture, host, &command, &before, &response).await;
}

#[tokio::test]
async fn hardening_recall_cursor_checkpoint_failure_keeps_the_published_version() {
    let fixture = Fixture::new();
    let host = fixture.open();
    fixture.seed(&host).await;
    let before = observe(&host).await;
    let command = fixture.completion("cursor-checkpoint", "alpha", 9);
    let cursor_path = fixture.config.state_dir.join("recall-policy-cursor.json");
    let durable_cursor: ProjectionCursor = serde_json::from_value(read_json(&cursor_path)).unwrap();
    assert_eq!(durable_cursor, before.cursor);

    let blocked = BlockedFile::new(cursor_path);
    let mut deltas = host.state.deltas.subscribe();
    let response = process_text(&host.state, &command.to_string()).await;
    let event = outcome_event(&response);
    let after = observe(&host).await;
    drop(blocked);

    if event.meta.command_or_event_type == RECALL_POLICY_COMMAND_FAILED {
        assert_no_delta(&mut deltas);
        assert_eq!(
            after.cursor, durable_cursor,
            "FAILED must not advertise an uncommitted version, sequence, or hash"
        );
    }

    finish_replay(&fixture, host, &command, &before, &response).await;
}

#[tokio::test]
async fn hardening_recall_receipt_checkpoint_retry_survives_reopen() {
    let fixture = Fixture::new();
    let host = fixture.open();
    fixture.seed(&host).await;
    let before = observe(&host).await;
    let command = fixture.completion("receipt-checkpoint", "alpha", 9);
    let blocked = BlockedFile::new(fixture.config.state_dir.join("recall-policy-receipts.json"));
    let first = process_text(&host.state, &command.to_string()).await;
    let first_kind = outcome_event(&first).meta.command_or_event_type;
    assert!(matches!(
        first_kind.as_str(),
        RECALL_POLICY_COMMAND_FAILED | RECALL_POLICY_COMMAND_ACCEPTED
    ));
    drop(blocked);

    let retry = process_text(&host.state, &command.to_string()).await;
    let accepted = outcome_event(&retry);
    assert_eq!(
        accepted.meta.command_or_event_type,
        RECALL_POLICY_COMMAND_ACCEPTED
    );
    assert_eq!(accepted.version, before.cursor.version + 1);
    let committed = observe(&host).await;
    drop(host);

    let reopened = fixture.open();
    let mut deltas = reopened.state.deltas.subscribe();
    let replay = process_text(&reopened.state, &command.to_string()).await;
    assert_eq!(
        replay.direct, retry.direct,
        "an accepted retry must not exist only in the old process's receipt cache"
    );
    assert_no_delta(&mut deltas);
    assert_eq!(
        observe(&reopened).await,
        committed,
        "reopen and replay must not commit the command twice"
    );
    assert_eq!(committed.projection.working_set_entries, 9);
    assert_eq!(committed.sessions["beta"], before.sessions["beta"]);
    fixture.assert_room_fields(&reopened);
}

#[tokio::test]
async fn hardening_recall_failed_receipt_save_does_not_change_the_cache() {
    let fixture = Fixture::new();
    let host = fixture.open();
    fixture.seed(&host).await;
    let mut store = host.state.policy_store.lock().await;
    let incumbent = store.receipt("seed-alpha").unwrap().clone();
    let mut candidate = incumbent.clone();
    candidate.idempotency_key = "unwritten-receipt".into();
    candidate.outcome.meta.idempotency_key = candidate.idempotency_key.clone();
    let blocked = BlockedFile::new(fixture.config.state_dir.join("recall-policy-receipts.json"));
    let result = store.save_receipt(candidate.clone());
    let leaked = store.receipt(&candidate.idempotency_key).cloned();
    let retained = store
        .receipt(&incumbent.idempotency_key)
        .unwrap()
        .clone();
    drop(blocked);

    assert!(
        result.is_err(),
        "the real atomic replacement must reject a directory target"
    );
    assert_eq!(
        retained.outcome, incumbent.outcome,
        "a failed save must preserve an existing receipt"
    );
    assert!(
        leaked.is_none(),
        "save_receipt returned Err but exposed the unpersisted receipt"
    );

    store.save_receipt(candidate.clone()).unwrap();
    drop(store);
    drop(host);
    let reopened = fixture.open();
    let store = reopened.state.policy_store.lock().await;
    assert_eq!(
        store
            .receipt(&candidate.idempotency_key)
            .unwrap()
            .outcome,
        candidate.outcome
    );
    assert_eq!(
        store
            .receipt(&incumbent.idempotency_key)
            .unwrap()
            .outcome,
        incumbent.outcome
    );
}

#[tokio::test]
async fn hardening_recall_failed_judgment_save_does_not_change_the_next_decision() {
    let fixture = Fixture::new();
    let host = fixture.open();
    fixture.seed(&host).await;
    let before = observe(&host).await;
    let command = fixture.command(
        protocol::RECALL_POLICY_JUDGED_MODE,
        "judge-work",
        "alpha",
        json!({"judged_mode": {"mode": "work", "source": protocol::RECALL_POLICY_JUDGED_MODE_SOURCE, "revision": "fixture"}}),
    );
    let blocked = BlockedFile::new(fixture.config.state_dir.join("recall-policy-sessions.json"));
    let response = process_text(&host.state, &command.to_string()).await;
    let event = outcome_event(&response);
    let after = observe(&host).await;
    drop(blocked);

    if event.meta.command_or_event_type == RECALL_POLICY_COMMAND_FAILED {
        assert_eq!(
            after.sessions, before.sessions,
            "an unpersisted judgment must not influence the next turn"
        );
    } else {
        assert_eq!(event.meta.command_or_event_type, RECALL_POLICY_SNAPSHOT);
    }

    drop(host);
    let reopened = fixture.open();
    assert_eq!(observe(&reopened).await, after);
    let retry = process_text(&reopened.state, &command.to_string()).await;
    assert_eq!(
        outcome_event(&retry).meta.command_or_event_type,
        RECALL_POLICY_SNAPSHOT
    );
    let judged = observe(&reopened).await;
    assert_ne!(judged.sessions["alpha"], before.sessions["alpha"]);
    assert_eq!(judged.sessions["beta"], before.sessions["beta"]);
    drop(reopened);

    let reopened = fixture.open();
    assert_eq!(observe(&reopened).await, judged);
    let evaluate = fixture.command(
        protocol::RECALL_POLICY_EVALUATE,
        "consume-judgment",
        "alpha",
        json!({"facts": {"query_route": {"intent": "general"}, "working_set_present": true}}),
    );
    let response = process_text(&reopened.state, &evaluate.to_string()).await;
    let accepted = outcome_event(&response);
    assert_eq!(
        accepted.meta.command_or_event_type,
        RECALL_POLICY_COMMAND_ACCEPTED
    );
    assert_eq!(
        accepted.state.unwrap().resolved_mode,
        protocol::RecallResolvedMode::Work
    );
    fixture.assert_room_fields(&reopened);
}

#[tokio::test]
async fn hardening_recall_unavailable_commit_record_preserves_live_and_durable_state() {
    let fixture = Fixture::new();
    let host = fixture.open();
    fixture.seed(&host).await;
    let before = observe(&host).await;
    let files_before = fixture.checkpoint_bytes();
    let command = fixture.completion("commit-record-blocked", "alpha", 9);
    let commit_path = fixture.config.state_dir.join("recall-policy-commit.json");
    fs::create_dir(&commit_path).unwrap();
    let mut deltas = host.state.deltas.subscribe();

    let response = process_text(&host.state, &command.to_string()).await;
    fs::remove_dir(&commit_path).unwrap();

    assert_eq!(
        outcome_event(&response).meta.command_or_event_type,
        RECALL_POLICY_COMMAND_FAILED
    );
    assert_no_delta(&mut deltas);
    assert_eq!(
        observe(&host).await,
        before,
        "no live state may precede the commit record"
    );
    assert_eq!(
        fixture.checkpoint_bytes(),
        files_before,
        "no checkpoint may precede the commit record"
    );
    finish_replay(&fixture, host, &command, &before, &response).await;
}

#[tokio::test]
async fn hardening_recall_interrupted_materialization_recovers_before_replay() {
    for file in [
        "recall-policy-sessions.json",
        "recall-policy-cursor.json",
        "recall-policy-receipts.json",
    ] {
        let mut fixture = Fixture::new();
        let host = fixture.open();
        fixture.seed(&host).await;
        let before = observe(&host).await;
        let command = fixture.completion("recover-commit", "alpha", 9);
        let blocked = BlockedFile::new(fixture.config.state_dir.join(file));
        let mut deltas = host.state.deltas.subscribe();
        let response = process_text(&host.state, &command.to_string()).await;
        let accepted = outcome_event(&response);
        let committed = observe(&host).await;
        let commit_path = fixture.config.state_dir.join("recall-policy-commit.json");
        let pending = fs::read(&commit_path)
            .expect("keep the authoritative commit until every checkpoint lands");

        assert_eq!(
            accepted.meta.command_or_event_type,
            RECALL_POLICY_COMMAND_ACCEPTED
        );
        assert!(deltas.try_recv().is_ok());
        assert_eq!(committed.projection.working_set_entries, 9);
        assert_eq!(committed.sessions["beta"], before.sessions["beta"]);
        assert_eq!(committed.cursor.version, before.cursor.version + 1);

        let incompatible = fixture.completion("different-commit", "alpha", 11);
        let refused = process_text(&host.state, &incompatible.to_string()).await;
        assert_eq!(
            outcome_event(&refused).meta.command_or_event_type,
            RECALL_POLICY_COMMAND_FAILED
        );
        assert_no_delta(&mut deltas);
        assert_eq!(observe(&host).await, committed);
        assert_eq!(
            fs::read(&commit_path).unwrap(),
            pending,
            "a new command must not replace unfinished recovery"
        );

        let replay = process_text(&host.state, &command.to_string()).await;
        assert_eq!(replay.direct, response.direct);
        assert_no_delta(&mut deltas);

        let mut root = host.state.room_store.read_root().unwrap();
        root["unrelated"]["later"] = json!("written after the policy commit");
        root["recallPolicy"]["extension"]["later"] = json!(true);
        host.state.room_store.write_room_state(&root).unwrap();
        fixture.room_root = root;
        drop(host);

        assert!(
            fixture.try_open().is_err(),
            "startup must not serve a partial checkpoint"
        );
        assert_eq!(fs::read(&commit_path).unwrap(), pending);
        drop(blocked);

        let reopened = fixture.open();
        let mut deltas = reopened.state.deltas.subscribe();
        assert_eq!(
            observe(&reopened).await,
            committed,
            "recovery must precede projection and session loading"
        );
        assert_eq!(
            reopened.state.room_store.load().unwrap(),
            committed.projection
        );
        assert!(
            !commit_path.exists(),
            "retire the record only after complete materialization"
        );
        fixture.assert_room_fields(&reopened);
        let replay = process_text(&reopened.state, &command.to_string()).await;
        assert_eq!(
            replay.direct, response.direct,
            "recovery must keep the original accepted event identity"
        );
        assert_no_delta(&mut deltas);
        assert_eq!(observe(&reopened).await, committed);

        let mut changed_body = command.clone();
        changed_body["refresh"]["entries"] = json!(12);
        let conflict = process_text(&reopened.state, &changed_body.to_string()).await;
        assert_eq!(
            outcome_event(&conflict).meta.command_or_event_type,
            RECALL_POLICY_COMMAND_REFUSED
        );
        assert_no_delta(&mut deltas);
        assert_eq!(
            observe(&reopened).await,
            committed,
            "a recovered retry key cannot authorize another body"
        );
    }
}

#[tokio::test]
async fn hardening_recall_corrupt_recovery_record_refuses_without_checkpoint_writes() {
    let fixture = Fixture::new();
    let host = fixture.open();
    fixture.seed(&host).await;
    let command = fixture.completion("corrupt-recovery", "alpha", 9);
    let blocked = BlockedFile::new(fixture.config.state_dir.join("recall-policy-sessions.json"));
    let response = process_text(&host.state, &command.to_string()).await;
    assert_eq!(
        outcome_event(&response).meta.command_or_event_type,
        RECALL_POLICY_COMMAND_ACCEPTED
    );
    let committed = observe(&host).await;
    let commit_path = fixture.config.state_dir.join("recall-policy-commit.json");
    let valid = fs::read(&commit_path).unwrap();
    drop(host);
    drop(blocked);
    let checkpoints = fixture.checkpoint_bytes();

    let parsed: Value = serde_json::from_slice(&valid).unwrap();
    let mut foreign = parsed.clone();
    foreign["room"] = json!("another-room");
    let mut inconsistent = parsed.clone();
    inconsistent["checkpoint"]["cursor"]["state_hash"] = json!("not-the-projection-hash");
    let mut unknown = parsed;
    unknown["unexpected"] = json!(true);

    for corrupt in [
        b"{".to_vec(),
        serde_json::to_vec(&foreign).unwrap(),
        serde_json::to_vec(&inconsistent).unwrap(),
        serde_json::to_vec(&unknown).unwrap(),
    ] {
        fs::write(&commit_path, &corrupt).unwrap();
        assert!(
            fixture.try_open().is_err(),
            "a corrupt recovery record must not fall back to partial files"
        );
        assert_eq!(fixture.checkpoint_bytes(), checkpoints);
        assert_eq!(
            fs::read(&commit_path).unwrap(),
            corrupt,
            "a refusal must preserve the recovery evidence"
        );
    }

    fs::write(&commit_path, valid).unwrap();
    let reopened = fixture.open();
    let mut deltas = reopened.state.deltas.subscribe();
    assert_eq!(observe(&reopened).await, committed);
    let replay = process_text(&reopened.state, &command.to_string()).await;
    assert_eq!(replay.direct, response.direct);
    assert_no_delta(&mut deltas);
    fixture.assert_room_fields(&reopened);
}

#[tokio::test]
async fn hardening_recall_parked_commit_frees_readers_and_drains_after_cancellation() {
    let fixture = Fixture::new();
    let host = fixture.open();
    let first = fixture.completion("parked-commit", "alpha", 3);
    let before = observe(&host).await;
    let mut deltas = host.state.deltas.subscribe();
    let (parked, entered) = tokio::sync::oneshot::channel();
    let (release, gate) = std::sync::mpsc::channel();
    host.state.policy_store.lock().await.before_commit = Some(Box::new(move || {
        parked.send(()).unwrap();
        gate.recv_timeout(Duration::from_secs(5)).expect("release parked checkpoint");
    }));

    let state = host.state.clone();
    let frame = first.to_string();
    let writing = tokio::spawn(async move { process_text(&state, &frame).await });
    tokio::time::timeout(Duration::from_secs(5), entered).await.unwrap().unwrap();
    let read = tokio::time::timeout(Duration::from_secs(1), health(State(host.state.clone()))).await;

    writing.abort();
    assert!(writing.await.is_err_and(|error| error.is_cancelled()));
    host.state.cancellation.cancel();
    host.state.tasks.close();
    let drained_early = {
        let drained = host.state.tasks.wait();
        tokio::pin!(drained);
        futures_util::poll!(drained.as_mut()).is_ready()
    };
    assert_no_delta(&mut deltas);
    release.send(()).unwrap();
    host.state.tasks.wait().await;

    let head = read.expect("a parked checkpoint blocked the room reader").0;
    assert_eq!(head["state_hash"], before.cursor.state_hash);
    assert!(!drained_early, "room shutdown abandoned admitted writes");
    let first_delta: DeltaEvent = serde_json::from_str(&deltas.try_recv().unwrap()).unwrap();
    assert_eq!(first_delta.base_version, before.cursor.version);
    assert_no_delta(&mut deltas);
    let late = fixture.completion("closed-room", "beta", 8);
    let refused = process_text(&host.state, &late.to_string()).await;
    assert_eq!(outcome_event(&refused).failure.unwrap().code, "room_closing");
    assert_no_delta(&mut deltas);
    drop(host);

    let reopened = fixture.open();
    let replay = process_text(&reopened.state, &first.to_string()).await;
    assert_eq!(first_delta.source_event_ids, [outcome_event(&replay).meta.event_id]);
    let committed = observe(&reopened).await;
    assert_eq!(committed.cursor.version, before.cursor.version + 1);
    assert_eq!(committed.sessions["alpha"].projection(String::new()).working_set_entries, 3);
}

#[tokio::test]
async fn hardening_recall_queued_writers_keep_both_sessions_in_publication_order() {
    let fixture = Fixture::new();
    let host = fixture.open();
    let before = observe(&host).await;
    let mut deltas = host.state.deltas.subscribe();
    let gate = host.state.policy_store.lock().await;
    let alpha = fixture.completion("queued-alpha", "alpha", 3).to_string();
    let beta = fixture.completion("queued-beta", "beta", 5).to_string();
    let first = process_text(&host.state, &alpha);
    let second = process_text(&host.state, &beta);
    tokio::pin!(first, second);
    assert!(futures_util::poll!(first.as_mut()).is_pending());
    assert!(futures_util::poll!(second.as_mut()).is_pending());

    host.state.cancellation.cancel();
    host.state.tasks.close();
    let drained = host.state.tasks.wait();
    tokio::pin!(drained);
    assert!(futures_util::poll!(drained.as_mut()).is_pending(), "shutdown forgot the queued writes");
    drop(gate);
    let (first, second, ()) = tokio::join!(first, second, drained);
    let mut version = before.cursor.version;
    for reply in [first, second] {
        let accepted = outcome_event(&reply);
        let delta: DeltaEvent = serde_json::from_str(&deltas.try_recv().unwrap()).unwrap();
        assert_eq!(delta.source_event_ids, [accepted.meta.event_id]);
        assert_eq!(delta.base_version, version);
        version += 1;
        assert_eq!(delta.next_version, version);
        assert_eq!(accepted.version, version);
    }
    assert_no_delta(&mut deltas);

    let reopened = fixture.open();
    let committed = observe(&reopened).await;
    assert_eq!(committed.cursor.version, version);
    assert_eq!(committed.sessions["alpha"].projection(String::new()).working_set_entries, 3);
    assert_eq!(committed.sessions["beta"].projection(String::new()).working_set_entries, 5);
}

#[tokio::test]
async fn hardening_recall_room_reads_crossing_journal_repair_keep_the_committed_version() {
    let fixture = Fixture::new();
    let host = fixture.open();
    fixture.seed(&host).await;
    let before = observe(&host).await;
    let started_before_commit = host.state.runtime.lock().await.mirrored_policy_version();
    let mut raw = host.state.room_store.read_root().unwrap();
    let blocked = BlockedFile::new(fixture.config.state_dir.join("recall-policy-sessions.json"));
    let change = fixture.completion("committed-pending", "alpha", 9);
    let accepted = outcome_event(&process_text(&host.state, &change.to_string()).await);
    let journal = fixture.config.state_dir.join("recall-policy-commit.json");
    assert_eq!(accepted.meta.command_or_event_type, RECALL_POLICY_COMMAND_ACCEPTED);
    assert!(journal.is_file());

    // A valid old policy plus a new, independently owned field while recovery is pending.
    raw["recallPolicy"]["extension"]["external"] = json!(true);
    host.state.room_store.write_room_state(&raw).unwrap();
    let started_during_repair = host.state.runtime.lock().await.mirrored_policy_version();
    let mut read = fixture.command(protocol::ROOM_STATE, "pending-native", "alpha", json!({
        "room_request": {"action": "read"}
    }));
    read["projection_id"] = json!(protocol::ROOM_PROJECTION_ID);
    let native = process_text(&host.state, &read.to_string()).await;
    let native: Value = serde_json::from_str(&native.direct[0]).unwrap();
    assert_eq!(native["result"]["recallPolicy"]["workingSetEntries"], 9);
    assert_eq!(native["result"]["recallPolicy"]["extension"], raw["recallPolicy"]["extension"]);
    assert_eq!(native["sequence"], accepted.meta.sequence);
    let ack = fixture.command(protocol::RECALL_POLICY_ACKNOWLEDGE, "old-ack", "alpha", json!({
        "version": before.cursor.version, "sequence": before.cursor.sequence
    }));
    let stale = outcome_event(&process_text(&host.state, &ack.to_string()).await);
    assert_eq!(stale.failure.unwrap().code, "stale_acknowledgement");
    assert_eq!(stale.meta.state_hash, accepted.meta.state_hash);
    assert_eq!(stale.state, accepted.state);

    drop(blocked);
    let resync = fixture.command(protocol::RECALL_POLICY_RESYNC, "repair-now", "alpha", json!({}));
    let reply = process_text(&host.state, &resync.to_string()).await;
    let snapshot: SnapshotEvent = serde_json::from_str(&reply.direct[0]).unwrap();
    assert_eq!(snapshot.version, accepted.version);
    assert!(!journal.exists());

    // The raw read has returned old bytes, but the repair completed before its response.
    let runtime = host.state.runtime.lock().await;
    for started_at in [started_before_commit, started_during_repair] {
        let mut in_flight = raw.clone();
        runtime.overlay_room_policy(&mut in_flight, started_at);
        assert_eq!(in_flight["recallPolicy"]["workingSetEntries"], 9);
        assert_eq!(in_flight["recallPolicy"]["extension"], raw["recallPolicy"]["extension"]);
    }
    let settled = runtime.mirrored_policy_version();
    assert_eq!(settled, Some(snapshot.version));
    let mut fresh = raw.clone();
    runtime.overlay_room_policy(&mut fresh, settled);
    assert_eq!(fresh, raw, "a new inspection outside the transition still reports the file");
}

#[tokio::test]
async fn session_recall_policy_modes_stay_isolated_and_fallback_to_room_default() {
    let fixture = Fixture::new();
    let host = fixture.open();

    let subscribe = |key: &str, session: &str| {
        fixture
            .command(protocol::RECALL_POLICY_SUBSCRIBE, key, session, json!({}))
            .to_string()
    };
    let set_mode = |key: &str, session: &str, base_version: u64, mode: &str| {
        fixture
            .command(
                protocol::RECALL_POLICY_SET_REQUESTED_MODE,
                key,
                session,
                json!({
                    "base_version": base_version,
                    "mutations": [{
                        "mutation_type": "field_update",
                        "field": "requested_mode",
                        "value": mode
                    }]
                }),
            )
            .to_string()
    };
    let evaluate = |key: &str, session: &str, intent: &str, tool_evidence: bool| {
        fixture
            .command(
                protocol::RECALL_POLICY_EVALUATE,
                key,
                session,
                json!({
                    "facts": {
                        "query_route": {
                            "intent": intent,
                            "terms": ["cargo", "build"],
                            "required_terms": [],
                            "recognized_entities": []
                        },
                        "active_project": "the-athanor",
                        "conversation_tokens": 500,
                        "working_set_present": false,
                        "tool_evidence": tool_evidence
                    }
                }),
            )
            .to_string()
    };

    let initial: SnapshotEvent =
        serde_json::from_str(&process_text(&host.state, &subscribe("sub-init", "bard")).await.direct[0])
            .unwrap();
    assert_eq!(initial.state.requested_mode, protocol::RecallRequestedMode::Auto);

    let bard_set = outcome_event(
        &process_text(&host.state, &set_mode("set-bard", "bard", initial.version, "conversation")).await,
    );
    assert_eq!(bard_set.meta.command_or_event_type, RECALL_POLICY_COMMAND_ACCEPTED);
    assert_eq!(
        bard_set.state.as_ref().unwrap().requested_mode,
        protocol::RecallRequestedMode::Conversation
    );
    assert_eq!(
        bard_set.state.as_ref().unwrap().resolved_mode,
        protocol::RecallResolvedMode::Conversation
    );

    let work_set = outcome_event(
        &process_text(&host.state, &set_mode("set-work", "work", bard_set.version, "work")).await,
    );
    assert_eq!(work_set.meta.command_or_event_type, RECALL_POLICY_COMMAND_ACCEPTED);
    assert_eq!(
        work_set.state.as_ref().unwrap().requested_mode,
        protocol::RecallRequestedMode::Work
    );
    assert_eq!(
        work_set.state.as_ref().unwrap().resolved_mode,
        protocol::RecallResolvedMode::Work
    );

    // Bard keeps Conversation even after Work pinned its own session.
    let bard_snap: SnapshotEvent =
        serde_json::from_str(&process_text(&host.state, &subscribe("sub-bard", "bard")).await.direct[0])
            .unwrap();
    assert_eq!(bard_snap.state.requested_mode, protocol::RecallRequestedMode::Conversation);
    assert_eq!(bard_snap.state.resolved_mode, protocol::RecallResolvedMode::Conversation);

    // Evaluating Bard with technical_project + tool_evidence still stays in Conversation.
    let bard_eval = outcome_event(
        &process_text(&host.state, &evaluate("eval-bard", "bard", "technical_project", true)).await,
    );
    assert_eq!(bard_eval.meta.command_or_event_type, RECALL_POLICY_COMMAND_ACCEPTED);
    assert_eq!(
        bard_eval.decision.as_ref().unwrap().resolved_mode,
        protocol::RecallResolvedMode::Conversation
    );
    assert_eq!(
        bard_eval.state.as_ref().unwrap().requested_mode,
        protocol::RecallRequestedMode::Conversation
    );

    // Evaluating Work with a casual prompt still stays in Work.
    let work_eval = outcome_event(
        &process_text(&host.state, &evaluate("eval-work", "work", "general", false)).await,
    );
    assert_eq!(work_eval.meta.command_or_event_type, RECALL_POLICY_COMMAND_ACCEPTED);
    assert_eq!(
        work_eval.decision.as_ref().unwrap().resolved_mode,
        protocol::RecallResolvedMode::Work
    );

    // A fresh session with no override falls back to the room default (auto), not Work or Bard.
    let fresh_snap: SnapshotEvent =
        serde_json::from_str(&process_text(&host.state, &subscribe("sub-fresh", "fresh")).await.direct[0])
            .unwrap();
    assert_eq!(fresh_snap.state.requested_mode, protocol::RecallRequestedMode::Auto);
    assert_eq!(
        host.state.room_store.load().unwrap().requested_mode,
        protocol::RecallRequestedMode::Auto
    );

    // Session modes survive Host restart.
    drop(host);
    let reopened = fixture.open();
    let bard_after: SnapshotEvent =
        serde_json::from_str(&process_text(&reopened.state, &subscribe("sub-bard-2", "bard")).await.direct[0])
            .unwrap();
    let work_after: SnapshotEvent =
        serde_json::from_str(&process_text(&reopened.state, &subscribe("sub-work-2", "work")).await.direct[0])
            .unwrap();
    let fresh_after: SnapshotEvent =
        serde_json::from_str(&process_text(&reopened.state, &subscribe("sub-fresh-2", "fresh")).await.direct[0])
            .unwrap();
    assert_eq!(bard_after.state.requested_mode, protocol::RecallRequestedMode::Conversation);
    assert_eq!(work_after.state.requested_mode, protocol::RecallRequestedMode::Work);
    assert_eq!(fresh_after.state.requested_mode, protocol::RecallRequestedMode::Auto);
}
