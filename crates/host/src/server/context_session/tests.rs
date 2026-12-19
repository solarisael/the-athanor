use super::*;
use crate::config::KnockAutonomy;

struct Fixture {
    root: std::path::PathBuf,
    state: AppState,
    meta: CommandMeta,
}

impl Fixture {
    fn new() -> Self {
        Self::with_substrate(None, None)
    }

    fn with_substrate(pool: Option<sqlx::PgPool>, operator: Option<String>) -> Self {
        Self::with_substrate_config(pool, None, "test-house".into(), operator)
    }

    fn with_substrate_config(
        pool: Option<sqlx::PgPool>,
        database_url: Option<String>,
        house_id: String,
        operator: Option<String>,
    ) -> Self {
        let root = std::env::temp_dir().join(format!("athanor-context-{}", new_id()));
        let config = HostConfig {
            bind: "127.0.0.1:0".parse().unwrap(),
            bearer_token: "test-token".into(),
            room_dir: root.join("room"),
            state_dir: root.join("state"),
            house_dir: None,
            house_id: house_id.clone(),
            room: "test-room".into(),
            spirit: "Test".into(),
            session: "host-session".into(),
            database_url,
            nats_url: None,
            nats_auth: None,
            knock_autonomy: KnockAutonomy::Off,
            operator,
        };
        crate::store::atomic_json_write(&config.room_state_path(), &json!({
            "room":"test-room","operator":"Operator","agentName":"Test","embodiedSpirit":"Test",
            "recallPolicy":{"requestedMode":"auto","resolvedMode":"conversation","activeProject":null,"resolutionReason":"default",
                "lastRefreshReason":null,"lastRefreshAt":null,"workingSetEntries":0,"recoveryPending":false,"recoveryTerms":[],"degraded":null,"updatedAt":null}
        })).unwrap();
        let state = Host::new(config, pool, CancellationToken::new(), TaskTracker::new())
            .unwrap()
            .state;
        let meta = CommandMeta {
            schema_version: 1,
            message_id: "request".into(),
            house_id,
            sender_room: "test-room".into(),
            sender_spirit: "Test".into(),
            sender_session: "caller-session".into(),
            recipient: "house-host".into(),
            correlation_id: "request".into(),
            causation_id: String::new(),
            reply_target: "caller-session".into(),
            idempotency_key: "request".into(),
            source_record_refs: vec![],
            scope: "room:test-room:recall_policy".into(),
            visibility: "operator".into(),
            authority_class: "room_state".into(),
            created_at: timestamp(),
            expires_at: "2099-01-01T00:00:00Z".into(),
            max_hops: 1,
            projection_id: "context".into(),
        };
        Self { root, state, meta }
    }

    async fn prove_frame(&self) {
        self.prove_frame_with_continuity(Vec::new()).await;
    }

    async fn prove_frame_with_continuity(&self, continuity: Vec<Value>) {
        let authentication = authenticate_presence(&self.state, &self.meta).unwrap();
        let body = "Current authenticated identity";
        let material = materials::material(
            "identity:active-spirit".into(),
            json!({"kind":"identity","source":"active_spirit.md","sha256":format!("{:x}",Sha256::digest(body.as_bytes()))}),
            "identity",
            body.into(),
            1000,
        );
        let request = serde_json::from_value(
            json!({"binding":authentication.binding,"identity":[material],"continuity":continuity,"previousBoat":null}),
        )
        .unwrap();
        let ledger = PresenceLedger {
            repair_rule_ids: vec!["rule:prior".into()],
            ..PresenceLedger::default()
        };
        self.state
            .runtime
            .lock()
            .await
            .presence
            .open_carrying(&authentication, "proven-frame", request, Some(ledger))
            .unwrap();
    }

    async fn request(&self, turn: &str) -> Value {
        self.request_for(
            turn,
            Capabilities {
                automatic_recall: false,
                top_level: true,
            },
            false,
        )
        .await
    }

    async fn request_for(
        &self,
        turn: &str,
        capabilities: Capabilities,
        native_user: bool,
    ) -> Value {
        let response = lesson_plan(&self.state,self.meta.clone(),json!({
            "turnId":turn,"activeProject":null,"managerAvailable":false,"deadline":now_ms()+CONTEXT_BUDGET_MS,
            "nativeUser":native_user,"capabilities":capabilities
        })).await;
        let envelope: Value = serde_json::from_str(&response.direct[0]).unwrap();
        let token = envelope["result"]["token"]
            .as_str()
            .expect("real native lesson plan token");
        json!({"turnId":turn,"prompt":"hello","nativeUser":native_user,"visibleTurnIds":[turn],
            "history":[{"kind":"user","text":"hello","turnId":turn}],"existingBlockKinds":[],
            "contextCharacters":5,"userTurnOrdinal":1,"freshConversation":false,"activeProject":null,
            "toolEvidenceRevision":0,"toolEvidenceEpoch":"test-epoch","capabilities":capabilities,
            "planToken":token,"credential":null,"legacyMemo":null,"priorPresence":null})
    }

    async fn attach(&self, session: &str) {
        use tower::ServiceExt;

        std::fs::write(self.root.join("room/AGENTS.md"), "Isolated test home.\n").unwrap();
        let attachment = json!({
            "action":"attach","conversationId":session,
            "instanceId":uuid::Uuid::new_v4(),"workspace":self.root,
            "harness":"omp","sessionFile":self.root.join("session.jsonl"),
            "processId":std::process::id(),"controls":[]
        });
        let response = crate::server::portable::router(self.state.clone())
            .oneshot(
                axum::http::Request::post("/session")
                    .header("authorization", "Bearer test-token")
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(attachment.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), axum::http::StatusCode::OK);
    }

    async fn orihon_mode(&self, session: &str, params: Value) -> Value {
        let mut meta = self.meta.clone();
        meta.sender_session = session.to_owned();
        meta.reply_target = session.to_owned();
        let request = serde_json::from_value(json!({
            "operation":"orihon_mode","target_scope":"room","params":params
        }))
        .unwrap();
        let response = crate::server::native_commands::organ(&self.state, meta, request).await;
        let envelope: Value = serde_json::from_str(&response.direct[0]).unwrap();

        assert_eq!(envelope["result"]["ok"], true, "{envelope}");
        envelope["result"].clone()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.state.cancellation.cancel();
        std::fs::remove_dir_all(&self.root).expect("remove only this test's state");
    }
}

fn legacy(turn: &str, body: &str) -> Value {
    json!({"version":1,"turns":[{"turnId":turn,"blocks":[{"kind":"recall-context","content":body,"details":null,"timestamp":1}]}]})
}

#[tokio::test]
async fn worker_context_discards_room_replay_and_legacy_continuity() {
    let fixture = Fixture::new();
    let kinds = [
        BlockKind::RoomContext,
        BlockKind::WakeContext,
        BlockKind::AnamnesisWake,
        BlockKind::HallwayBell,
        BlockKind::RecallContext,
        BlockKind::PresenceContext,
    ];
    let mut saved = SavedSession {
        turns: vec![cache::TurnBlocks {
            turn_id: "worker".into(),
            blocks: kinds
                .into_iter()
                .map(|kind| Block {
                    kind,
                    content: "Parent-only continuity".into(),
                    details: Value::Null,
                    timestamp: 1,
                })
                .collect(),
        }],
        woken: true,
        ..SavedSession::default()
    };
    assert!(cache::retire_recall(&mut saved));
    cache::commit(&fixture.state, &fixture.meta.sender_session, &saved).unwrap();
    let mut request = fixture
        .request_for(
            "worker",
            Capabilities {
                automatic_recall: false,
                top_level: false,
            },
            false,
        )
        .await;
    request["freshConversation"] = json!(true);
    request["legacyMemo"] = legacy("worker", "Another parent memory");
    request["priorPresence"] = json!({
        "frameId": "parent-frame",
        "frameRendered": "Parent identity"
    });
    let result = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    assert_eq!(result["turns"], json!([]));
    assert!(result["presenceSettlement"].is_null());
    assert!(result["presenceSettledContractId"].is_null());
    let persisted = cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();
    assert!(persisted.turns.is_empty());
    assert!(!persisted.woken);
    assert!(persisted.retired_dynamic_through.is_empty());

    // A cold resume must not restore the previous room wake from disk.
    *fixture.state.context_sessions.lock().await = ContextSessions::default();
    let request = fixture
        .request_for(
            "resumed",
            Capabilities {
                automatic_recall: false,
                top_level: false,
            },
            false,
        )
        .await;
    let resumed = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    assert_eq!(resumed["turns"], json!([]));
}

#[tokio::test]
async fn adoption_retires_old_evidence_preserves_static_bytes_and_ignores_later_legacy() {
    let fixture = Fixture::new();
    fixture.prove_frame().await;
    let mut request = fixture.request("first").await;
    request["legacyMemo"] = legacy("first", "original bytes\n");
    let mut wake = request["legacyMemo"]["turns"][0]["blocks"][0].clone();
    wake["kind"] = json!("wake-context");
    wake["content"] = json!("original wake bytes\n");
    request["legacyMemo"]["turns"][0]["blocks"]
        .as_array_mut()
        .unwrap()
        .push(wake);
    let first = prepare_inner(&fixture.state, &fixture.meta, request.clone())
        .await
        .unwrap();
    assert_eq!(first["replayed"], false);
    assert_eq!(first["invalidationReason"], "context-format-changed");
    let blocks = first["turns"][0]["blocks"].as_array().unwrap();
    assert!(
        blocks
            .iter()
            .any(|block| block["content"] == "original wake bytes\n")
    );
    assert!(!blocks.iter().any(|block| block["kind"] == "recall-context"));
    *fixture.state.context_sessions.lock().await = ContextSessions::default();
    request = fixture.request("first").await;
    request["legacyMemo"] = legacy("first", "poisoned replacement");
    let second = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    assert_eq!(second["turns"], first["turns"]);
}

#[tokio::test]
async fn prepare_passes_the_model_window_to_context_analysis() {
    let fixture = Fixture::new();
    let mut raw = fixture.request("first").await;
    raw["contextWindowTokens"] = json!(0);
    let parsed: ContextPrepareRequest = serde_json::from_value(raw.clone()).unwrap();
    let refused = recall::analysis(&fixture.state, &fixture.meta, &parsed, Vec::new())
        .await
        .unwrap_err();

    assert!(refused.contains("contextWindowTokens"), "{refused}");

    let degraded = prepare_inner(&fixture.state, &fixture.meta, raw)
        .await
        .unwrap();
    assert!(
        degraded["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| warning == "Context Host degraded"),
        "invalid contextWindowTokens must degrade context analysis: {degraded}"
    );

    let mut valid = fixture.request("second").await;
    valid["visibleTurnIds"] = json!(["first", "second"]);
    valid["contextWindowTokens"] = json!(1_000_000);
    valid["compactionThresholdTokens"] = json!(850_000);

    let prepared = prepare_inner(&fixture.state, &fixture.meta, valid)
        .await
        .unwrap();
    assert!(
        !prepared["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| warning == "Context Host degraded"),
        "valid model window must pass context analysis: {prepared}"
    );
    assert!(
        prepared["turns"][1]["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|block| block["kind"] == "room-context"),
        "valid model window must emit room-context: {prepared}"
    );
}

#[tokio::test]
async fn adoption_refuses_unknown_blocks_invisible_turns_and_foreign_plan_tokens() {
    let fixture = Fixture::new();
    let mut request = fixture.request("first").await;
    request["legacyMemo"] = legacy("invisible", "not admitted");
    assert!(
        prepare_inner(&fixture.state, &fixture.meta, request.clone())
            .await
            .is_err()
    );
    request["legacyMemo"] = legacy("first", "not admitted");
    request["legacyMemo"]["turns"][0]["blocks"][0]["kind"] = json!("tool-call");
    assert!(
        prepare_inner(&fixture.state, &fixture.meta, request.clone())
            .await
            .is_err()
    );
    request["legacyMemo"] = Value::Null;
    let mut foreign = fixture.meta.clone();
    foreign.sender_session = "another-session".into();
    assert!(
        prepare_inner(&fixture.state, &foreign, request)
            .await
            .is_err()
    );
    assert!(!cache::file(&fixture.state, &fixture.meta.sender_session).exists());
}

#[tokio::test]
async fn replay_requires_a_fresh_lesson_plan_and_compaction_retires_only_dynamic_authority() {
    let fixture = Fixture::new();
    fixture.prove_frame().await;
    let mut request = fixture.request("first").await;
    request["legacyMemo"] = legacy("first", "recall");
    let mut room_block = request["legacyMemo"]["turns"][0]["blocks"][0].clone();
    room_block["kind"] = json!("room-context");
    room_block["content"] = json!("identity");
    request["legacyMemo"]["turns"][0]["blocks"]
        .as_array_mut()
        .unwrap()
        .push(room_block);
    let first = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    let request = fixture.request("first").await;
    let plan_token = text(&request["planToken"]);
    assert!(
        session(&fixture.state, &fixture.meta.sender_session)
            .await
            .plans
            .contains_key(plan_token)
    );
    let mut context = session(&fixture.state, &fixture.meta.sender_session).await;
    invalidate(&fixture.state, &fixture.meta.sender_session, &mut context).unwrap();
    drop(context);
    let response = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    assert_eq!(response["replayed"], true);
    assert!(response["system_prompt_appendix"].is_object());
    assert!(response["presenceSettlement"].is_null());
    assert!(response["presenceSettledContractId"].is_null());
    let blocks = response["turns"][0]["blocks"].as_array().unwrap();
    assert!(blocks.iter().any(|block| block["kind"] == "room-context"));
    assert!(!blocks.iter().any(|block| block["kind"] == "recall-context"));
    assert!(
        !blocks
            .iter()
            .any(|block| block["kind"] == "presence-context")
    );
    assert!(first["system_prompt_appendix"].is_object());
    let saved = cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();
    assert!(!cache::has_kind(&saved, BlockKind::RecallContext));
    assert!(!cache::has_kind(&saved, BlockKind::PresenceContext));
    assert!(cache::has_kind(&saved, BlockKind::RoomContext));
}

#[tokio::test]
async fn expired_assembly_and_cancelled_wait_do_not_publish_a_turn() {
    let fixture = Fixture::new();
    let request = fixture.request("first").await;
    let token = text(&request["planToken"]).to_owned();
    session(&fixture.state, &fixture.meta.sender_session)
        .await
        .plans
        .get_mut(&token)
        .unwrap()
        .deadline = 0;
    assert!(
        prepare_inner(&fixture.state, &fixture.meta, request)
            .await
            .is_err()
    );
    assert!(!cache::file(&fixture.state, &fixture.meta.sender_session).exists());
    let request = fixture.request("second").await;
    let guard = session(&fixture.state, &fixture.meta.sender_session).await;
    let state = fixture.state.clone();
    let meta = fixture.meta.clone();
    let task = tokio::spawn(async move { prepare_inner(&state, &meta, request).await });
    tokio::task::yield_now().await;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    drop(guard);
    assert!(!cache::file(&fixture.state, &fixture.meta.sender_session).exists());
}

#[test]
fn judge_deadline_respects_commit_reserve() {
    assert!(judge_deadline(now_ms() + COMMIT_RESERVE_MS).is_none());
    assert!(judge_deadline(now_ms() + COMMIT_RESERVE_MS + 500).is_some());
}

#[test]
fn work_evidence_ages_once_per_ordinal_and_resets_with_the_harness_epoch() {
    let mut evidence = cache::WorkEvidence::default();
    assert!(!evidence.observe("first", 0, 1));
    assert!(evidence.observe("first", 1, 1));
    let last_kept = cache::WORK_DECAY_TURNS;
    let expired = last_kept + 1;
    assert!(evidence.observe("first", 1, last_kept));
    assert!(evidence.observe("first", 1, last_kept));
    assert!(!evidence.observe("first", 1, expired));
    assert!(!evidence.observe("second", 0, expired));
}

#[test]
fn utf16_ceiling_never_splits_an_astral_character() {
    let astral = char::from_u32(0x1f30d).unwrap();
    assert_eq!(clip(&format!("a{astral}b"), 2), "a");
    assert_eq!(clip(&format!("a{astral}b"), 3), format!("a{astral}"));
}

#[test]
fn active_empty_rerank_removes_raw_lanes_but_failure_preserves_them() {
    let raw = json!({"found":true,"retrievalCandidates":[{"id":1}],"rerankCandidates":[{"id":2}],
        "semanticChunks":[{"body":"semantic"}],"contentChunks":[{"body":"lexical"}],"canonMatches":[],"dateMatches":[]});
    let active = recall::prepare_viewport(raw.clone(), &json!({"retrievalCandidates":[]}), true);
    assert_eq!(active["found"], false);
    assert_eq!(active["semanticChunks"], json!([]));
    assert_eq!(active["contentChunks"], json!([]));
    assert!(active.get("rerankCandidates").is_none());
    let baseline = recall::prepare_viewport(
        raw.clone(),
        &json!({"retrievalCandidates":[{"id":1}]}),
        false,
    );
    assert_eq!(baseline["found"], true);
    assert_eq!(baseline["semanticChunks"], raw["semanticChunks"]);
    assert!(baseline.get("rerankCandidates").is_none());
}

#[test]
fn plan_receipt_keeps_choice_numbers_and_drops_text() {
    let source = json!({
        "schemaVersion":"jev-recall-receipt.v1","status":"shadow","reason":"selected-supplied-plan",
        "selectedIndex":1,"selectedAction":"skip","confidence":0.71,
        "choices":[
            {"index":0,"action":"search","query":"harbor query"},
            {"index":1,"action":"skip","probability":0.8},
            {"index":2,"action":"invented","probability":0.1}
        ],
        "query":"harbor query","subjectTerms":["harbor"]
    });
    let receipt = observations::receipt(&source);

    assert_eq!(receipt["selectedIndex"], 1);
    assert_eq!(receipt["selectedAction"], "skip");
    assert_eq!(receipt["confidence"], 0.71);
    assert_eq!(
        receipt["choices"],
        json!([{"index":0,"action":"search"},{"index":1,"action":"skip","probability":0.8}])
    );
    assert!(!receipt.to_string().contains("harbor"));
}

#[tokio::test]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL with canonical migrations"]
async fn native_guards_follow_the_resolved_turn_and_never_paste_lessons_verbatim() {
    use protocol::RecallResolvedMode::{Conversation, Quiet, Work};
    let url = std::env::var("ATHANOR_SUBSTRATE_TEST_DATABASE_URL").unwrap();
    let lower = url.to_ascii_lowercase();
    assert!(!lower.contains("solarisael_memory") && !lower.contains("solarisael-house"));
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .unwrap();
    sqlx::query(
        "CREATE TEMP TABLE lessons (LIKE public.lessons INCLUDING DEFAULTS INCLUDING GENERATED)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO pg_temp.lessons (id, lesson_key, title, lesson, always_on, tags)
        SELECT n, 'writing', 'pin ' || n, 'Standing instruction ' || n || '.', true,
        ARRAY['recall-mode:conversation','recall-mode:mixed'] FROM generate_series(1,35) n",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO pg_temp.lessons (id,lesson_key,title,lesson,always_on,tags,condition,interrupt_mode) VALUES
        (36,'coding','Work only','Code rule',true,'{}','{}',null),
        (37,'coding','Untagged trigger','Untagged guard',false,'{ttsr-approved}','{unsafe}','block'),
        (38,'writing','Both','Pinned and guarded',true,'{ttsr-approved,recall-mode:conversation,contextual}','{specific}','remind'),
        (39,'coding','Trigger','Guard only',false,'{ttsr-approved,recall-mode:work}','{refuse}','block'),
        (40,'design','Invalid','Mistyped mode',true,'{recall-mode:auto}','{}',null)")
        .execute(&pool).await.unwrap();
    let fixture = Fixture::with_substrate(Some(pool.clone()), None);
    let request = fixture.request("mode-pins").await;
    let plan = session(&fixture.state, &fixture.meta.sender_session)
        .await
        .plans[text(&request["planToken"])]
    .clone();
    let first = plan.response();
    assert_eq!(first["rules"].as_array().unwrap().len(), 1);
    assert_eq!(
        first["rules"][0]["rule"]["path"],
        "athanor://lessons/writing/38"
    );
    assert!(
        first["warnings"]
            .to_string()
            .contains("unknown Recall mode")
    );
    assert!(plan.corrected_rules(Conversation).is_none());
    assert_eq!(plan.corrected_rules(Quiet), Some(json!([])));
    let work_rules = plan.corrected_rules(Work).unwrap();
    let work_paths: Vec<&str> = work_rules
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["rule"]["path"].as_str())
        .collect();
    assert!(work_paths.contains(&"athanor://lessons/coding/37"));
    assert!(work_paths.contains(&"athanor://lessons/coding/39"));

    let prepared = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    let appendix = text(&prepared["system_prompt_appendix"]["text"]);
    for excluded in [
        "Standing instruction 1.",
        "Code rule",
        "Guard only",
        "Untagged guard",
        "Mistyped mode",
    ] {
        assert!(!appendix.contains(excluded));
        assert!(!prepared["turns"].to_string().contains(excluded));
    }
    let worker = lesson_plan(&fixture.state,fixture.meta.clone(),json!({
        "turnId":"worker","activeProject":null,"managerAvailable":true,"deadline":now_ms()+CONTEXT_BUDGET_MS,
        "nativeUser":false,"capabilities":{"automaticRecall":false,"topLevel":false}
    })).await;
    let envelope: Value = serde_json::from_str(&worker.direct[0]).unwrap();
    assert_eq!(envelope["result"]["rules"], first["rules"]);
    assert!(!envelope.to_string().contains("Standing instruction"));
    pool.close().await;
}

#[tokio::test]
async fn previous_turn_uses_the_last_assistant_before_this_native_turn() {
    let fixture = Fixture::new();
    let mut raw = fixture.request("current").await;
    raw["history"] = json!([
        {"kind":"user","text":"previous request","turnId":"previous"},
        {"kind":"assistant","text":"earlier draft","turnId":null},
        {"kind":"assistant","text":"final answer","turnId":null},
        {"kind":"user","text":"current reply","turnId":"current"}
    ]);
    let request: ContextPrepareRequest = serde_json::from_value(raw.clone()).unwrap();
    let previous = assembly::previous(&request, &SavedSession::default()).unwrap();
    assert_eq!(previous.0, "previous request");
    assert_eq!(previous.1, "final answer");
    raw["history"] = json!([{"kind":"user","text":"current reply","turnId":"current"}]);
    assert!(
        assembly::previous(
            &serde_json::from_value(raw).unwrap(),
            &SavedSession::default()
        )
        .is_none()
    );
}

#[tokio::test]
async fn unverified_legacy_and_rejected_unicode_rebuild_without_poisoning_the_next_turn() {
    let fixture = Fixture::new();
    let mut request = fixture.request("first").await;
    request["legacyMemo"] = legacy("first", "unverified old authority");
    let rebuilt = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    assert_eq!(rebuilt["adoption"], "rebuilt");
    assert_eq!(
        rebuilt["invalidationReason"],
        "legacy-context-identity-unverified"
    );
    assert!(
        !rebuilt["turns"]
            .to_string()
            .contains("unverified old authority")
    );

    let unicode = Fixture::new();
    let mut request = unicode.request("first").await;
    request["legacyRejection"] = json!("unpaired-surrogate");
    let rebuilt = prepare_inner(&unicode.state, &unicode.meta, request)
        .await
        .unwrap();
    assert_eq!(rebuilt["adoptionRejection"], "unpaired-surrogate");
    assert_eq!(rebuilt["adoption"], "rebuilt");
    let retry = unicode.request("first").await;
    let replay = prepare_inner(&unicode.state, &unicode.meta, retry)
        .await
        .unwrap();
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["turns"], rebuilt["turns"]);
}

#[tokio::test]
async fn embodiment_change_rotates_the_frame_and_retires_the_old_contract() {
    let mut fixture = Fixture::new();
    fixture.prove_frame().await;
    let request = fixture
        .request_for(
            "first",
            Capabilities {
                automatic_recall: false,
                top_level: true,
            },
            true,
        )
        .await;
    let first = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    let old_contract = text(&first["presenceSettlement"]["contractId"]).to_owned();
    assert!(!old_contract.is_empty());
    let old_frame = fixture
        .state
        .runtime
        .lock()
        .await
        .presence
        .session_state(&fixture.meta.sender_session)
        .unwrap()
        .0
        .frame_id
        .clone();
    let patch = serde_json::from_value(json!({"action":"patch","embodiedSpirit":"Other"})).unwrap();
    let room = crate::room_state::execute(
        &fixture.state.room_store,
        &fixture.state.config.room_dir,
        &fixture.state.config.spirit,
        patch,
    )
    .unwrap();
    assert_eq!(room["agentName"], "Test");
    fixture.meta.sender_spirit = "Other".into();
    let request = fixture
        .request_for(
            "first",
            Capabilities {
                automatic_recall: false,
                top_level: true,
            },
            true,
        )
        .await;
    let changed = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    assert_eq!(changed["invalidationReason"], "identity-epoch-changed");
    assert_eq!(changed["replayed"], false);
    assert_ne!(changed["presenceSettlement"]["contractId"], old_contract);
    let mut runtime = fixture.state.runtime.lock().await;
    let (frame, ledger) = runtime
        .presence
        .session_state(&fixture.meta.sender_session)
        .unwrap();
    assert_eq!(frame.binding.spirit, "Other");
    assert_ne!(frame.frame_id, old_frame);
    assert!(ledger.repair_rule_ids.contains(&"rule:prior".to_owned()));
    let settle = serde_json::from_value(
        json!({"contractId":old_contract,"attempt":1,"evaluatedDirectives":[],"violations":[],
        "decision":"accept","responseDigest":format!("{:x}",Sha256::digest(b"answer"))}),
    )
    .unwrap();
    assert!(
        runtime
            .presence
            .settle(&fixture.meta.sender_session, "old-contract", settle)
            .is_err()
    );
}

#[tokio::test]
async fn lesson_plan_requests_no_typesafe_credential_for_disabled_or_laya_only_grants() {
    let fixture = Fixture::new();
    fixture
        .request_for(
            "disabled",
            Capabilities {
                automatic_recall: true,
                top_level: true,
            },
            true,
        )
        .await;
    {
        let context = session(&fixture.state, &fixture.meta.sender_session).await;
        assert!(
            !context
                .plans
                .values()
                .find(|plan| plan.turn_id == "disabled")
                .unwrap()
                .requires_credential
        );
    }
    let marker = fixture.state.config.room_dir.join(".athanor-room.json");
    crate::store::atomic_json_write(&marker,&json!({"room":"test-room","jevMode":{"mode":"active","provider":"laya",
        "endpoint":"http://127.0.0.1:8790/v1/systemone","grant":{"purpose":"recall-mode","allowPrivateConversationPackets":true,"policyRevision":"mode-r1"}}})).unwrap();
    fixture
        .request_for(
            "laya",
            Capabilities {
                automatic_recall: true,
                top_level: true,
            },
            true,
        )
        .await;
    {
        let context = session(&fixture.state, &fixture.meta.sender_session).await;
        assert!(
            !context
                .plans
                .values()
                .find(|plan| plan.turn_id == "laya")
                .unwrap()
                .requires_credential
        );
    }
    crate::store::atomic_json_write(&marker,&json!({"room":"test-room","jevLessons":{"mode":"active","provider":"typesafe",
        "grant":{"purpose":"lesson-sieve","allowPrivateLessonPackets":true,"policyRevision":"test-r1"}}})).unwrap();
    fixture
        .request_for(
            "typesafe",
            Capabilities {
                automatic_recall: true,
                top_level: true,
            },
            true,
        )
        .await;
    {
        let context = session(&fixture.state, &fixture.meta.sender_session).await;
        assert!(
            context
                .plans
                .values()
                .find(|plan| plan.turn_id == "typesafe")
                .unwrap()
                .requires_credential
        );
    }
    fixture
        .request_for(
            "child",
            Capabilities {
                automatic_recall: false,
                top_level: false,
            },
            false,
        )
        .await;
    let context = session(&fixture.state, &fixture.meta.sender_session).await;
    assert!(
        !context
            .plans
            .values()
            .find(|plan| plan.turn_id == "child")
            .unwrap()
            .requires_credential
    );
}

#[tokio::test]
async fn canon_recall_and_operator_card_share_an_entity_without_a_presence_conflict() {
    let fixture = Fixture::new();
    let card = materials::operator_card(
        (3..=42)
            .map(|entity_id| akasha::operator_card::OperatorCardRow {
                entity_id,
                name: format!("fact-{entity_id}"),
                kind: "preference".into(),
                summary: format!("Standing fact {entity_id}."),
            })
            .collect(),
    );
    fixture.prove_frame_with_continuity(card).await;
    let recalled =
        materials::recalled(&json!({"canonMatches":[{"id":42,"summary":"Standing fact 42."}]}));

    assert_eq!(recalled.len(), 1);
    assert_eq!(recalled[0]["id"], "canon:42");
    assert_eq!(recalled[0]["authority"]["entity_id"], "42");

    let mut runtime = fixture.state.runtime.lock().await;
    let (frame, _) = runtime
        .presence
        .session_state(&fixture.meta.sender_session)
        .unwrap();
    let frame_id = frame.frame_id.clone();

    assert_eq!(frame.continuity.len(), 40);
    assert!(frame.rendered.contains("Standing fact 42."));
    assert!(frame.continuity.iter().any(|material| {
        material.id == "operator-card:42"
            && material.authority
                == summoning::presence::PresenceAuthority::Canon {
                    entity_id: "42".into(),
                }
    }));

    let request = serde_json::from_value(json!({
        "frameId":frame_id,"frameVersion":frame.version,"turnId":"same-row",
        "userText":"What is fact 42?","recalled":recalled,"lessons":[],"directives":[]
    }))
    .unwrap();
    let contract = runtime
        .presence
        .compile(&fixture.meta.sender_session, "same-row-compile", request)
        .expect("P19: a card row and recall of the same entity must compile together");

    assert_eq!(contract.frame_id, frame_id);
    assert_eq!(contract.turn_id, "same-row");
}

#[tokio::test]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL; creates and drops one isolated schema"]
async fn operator_card_is_reselected_when_embodiment_rotates_the_frame() {
    use futures_util::FutureExt;

    let url = std::env::var("ATHANOR_SUBSTRATE_TEST_DATABASE_URL")
        .expect("the operator card rotation proof requires a dedicated PostgreSQL URL");
    let lower = url.to_ascii_lowercase();

    assert!(
        !lower.contains("solarisael_memory") && !lower.contains("solarisael-house"),
        "refusing a live or production-looking database"
    );

    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .expect("isolated card database must be reachable");
    let schema = format!("athanor_context_card_{}", uuid::Uuid::new_v4().simple());
    sqlx::query(&format!("CREATE SCHEMA {schema}"))
        .execute(&pool)
        .await
        .expect("isolated card schema must create");
    let observation = std::panic::AssertUnwindSafe(async {
        sqlx::query(&format!("SET search_path TO {schema}, public"))
            .execute(&pool)
            .await
            .unwrap();
        akasha::migrations::run_migrations(&pool)
            .await
            .expect("canonical migrations must apply to the card schema");
        akasha::operator_registry::register_operator(
            &pool,
            &akasha::operator_registry::OperatorRegistration {
                unit: "card_test".into(),
                unit_name: "Card test unit".into(),
                key: "reader".into(),
                display_name: "Database Reader".into(),
            },
        )
        .await
        .unwrap();
        let params: protocol::CanonWriteParams = serde_json::from_value(json!({
            "room":"test-room","name":"working-preference","kind":"preference",
            "summary":"Standing fact selected from PostgreSQL.","weighty":true,
            "operator":"reader","subject":"reader","scope":"private",
            "attribution":{"actor":"Card regression","origin":"test:context-session"}
        }))
        .unwrap();
        let row = akasha::canon_write(&pool, params.try_into().unwrap())
            .await
            .unwrap();
        let card_id = format!("operator-card:{}", row.entity_id);
        let mut fixture = Fixture::with_substrate(Some(pool.clone()), Some("reader".into()));
        let request = fixture.request("before-rotation").await;
        let first = prepare_inner(&fixture.state, &fixture.meta, request)
            .await
            .unwrap();

        assert!(
            text(&first["system_prompt_appendix"]["text"])
                .contains("Standing fact selected from PostgreSQL.")
        );

        let (old_frame_id, old_card) = {
            let runtime = fixture.state.runtime.lock().await;
            let (frame, _) = runtime
                .presence
                .session_state(&fixture.meta.sender_session)
                .expect("P18: assembly must open a frame containing the database card");
            let card = frame
                .continuity
                .iter()
                .find(|material| material.id == card_id)
                .expect("P18: the initial frame must contain the reader's card row");

            (frame.frame_id.clone(), card.clone())
        };
        let patch =
            serde_json::from_value(json!({"action":"patch","embodiedSpirit":"Other"})).unwrap();
        crate::room_state::execute(
            &fixture.state.room_store,
            &fixture.state.config.room_dir,
            &fixture.state.config.spirit,
            patch,
        )
        .unwrap();
        fixture.meta.sender_spirit = "Other".into();
        let request = fixture.request("after-rotation").await;
        let changed = prepare_inner(&fixture.state, &fixture.meta, request)
            .await
            .unwrap();

        assert_eq!(changed["invalidationReason"], "identity-epoch-changed");

        let runtime = fixture.state.runtime.lock().await;
        let (frame, _) = runtime
            .presence
            .session_state(&fixture.meta.sender_session)
            .unwrap();
        let cards = frame
            .continuity
            .iter()
            .filter(|material| material.id.starts_with("operator-card:"))
            .collect::<Vec<_>>();

        assert_ne!(
            frame.frame_id, old_frame_id,
            "P18 must exercise a real frame rotation"
        );
        assert_eq!(frame.binding.spirit, "Other");
        assert_eq!(
            cards,
            vec![&old_card],
            "P18: rotation must reselect the card exactly once"
        );
        assert!(
            frame
                .rendered
                .contains("Standing fact selected from PostgreSQL.")
        );
    })
    .catch_unwind()
    .await;
    sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
        .execute(&pool)
        .await
        .expect("only the card test's schema must drop");
    pool.close().await;

    if let Err(panic) = observation {
        std::panic::resume_unwind(panic);
    }
}

#[tokio::test]
async fn lost_native_presence_invalidates_replay_and_credential_gating_uses_the_same_rule() {
    let fixture = Fixture::new();
    let capabilities = Capabilities {
        automatic_recall: false,
        top_level: true,
    };
    let request = fixture.request_for("first", capabilities, true).await;
    let first = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    assert!(first["presenceSettlement"]["contractId"].is_string());
    let old_generation = session(&fixture.state, &fixture.meta.sender_session)
        .await
        .saved
        .as_ref()
        .unwrap()
        .generation
        .clone();
    crate::store::atomic_json_write(&fixture.state.config.room_dir.join(".athanor-room.json"),
        &json!({"room":"test-room","jevLessons":{"mode":"active","provider":"typesafe",
            "grant":{"purpose":"lesson-sieve","allowPrivateLessonPackets":true,"policyRevision":"test-r1"}}})).unwrap();
    fixture.request_for("first", capabilities, true).await;
    {
        let context = session(&fixture.state, &fixture.meta.sender_session).await;
        assert!(
            context
                .plans
                .values()
                .filter(|plan| plan.turn_id == "first")
                .all(|plan| !plan.requires_credential)
        );
    }
    *fixture.state.context_sessions.lock().await = ContextSessions::default();
    fixture.state.runtime.lock().await.presence = PresenceRuntime::default();
    let request = fixture.request_for("first", capabilities, true).await;
    {
        let context = session(&fixture.state, &fixture.meta.sender_session).await;
        assert!(context.plans.values().any(|plan| plan.requires_credential));
    }
    let rebuilt = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    assert_eq!(rebuilt["replayed"], false);
    assert_eq!(rebuilt["invalidationReason"], "presence-frame-unavailable");
    assert!(
        fixture
            .state
            .runtime
            .lock()
            .await
            .presence
            .has_current_contract(
                &fixture.meta.sender_session,
                text(&rebuilt["presenceSettlement"]["contractId"])
            )
    );
    let context = session(&fixture.state, &fixture.meta.sender_session).await;
    let invalidation = context
        .saved
        .as_ref()
        .unwrap()
        .last_invalidation
        .as_ref()
        .unwrap();
    assert_eq!(invalidation.reason, "presence-frame-unavailable");
    assert_eq!(invalidation.prior_generation, old_generation);
    assert_ne!(context.saved.as_ref().unwrap().generation, old_generation);
    assert_eq!(invalidation.prior_content_sha256.len(), 64);
}

#[tokio::test]
async fn a_closed_frame_mid_turn_replaces_presence_without_duplicate_append() {
    let fixture = Fixture::new();
    let capabilities = Capabilities {
        automatic_recall: false,
        top_level: true,
    };
    let request = fixture.request_for("first", capabilities, true).await;
    prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    let mut request = fixture.request_for("boat", capabilities, true).await;
    request["visibleTurnIds"] = json!(["first", "boat"]);
    let before = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();

    // Sleep closes the Presence frame in the middle of the turn.
    fixture.state.runtime.lock().await.presence = PresenceRuntime::default();
    let mut request = fixture.request_for("boat", capabilities, true).await;
    request["visibleTurnIds"] = json!(["first", "boat"]);
    let after = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();

    assert_eq!(after["invalidationReason"], "presence-frame-unavailable");
    assert_eq!(after["turns"][0], before["turns"][0]);
    assert_eq!(
        after["system_prompt_appendix"]["hash"],
        before["system_prompt_appendix"]["hash"]
    );
    assert!(after["turn_message"].is_null());

    let boat_presence: Vec<&Value> = after["turns"][1]["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|block| block["kind"] == "presence-context")
        .collect();
    assert_eq!(
        boat_presence.len(),
        1,
        "sleep mid-turn must replace the stale Presence block, never duplicate it"
    );
    assert_ne!(
        boat_presence[0]["details"]["contractId"],
        before["presenceSettlement"]["contractId"]
    );
    assert!(
        fixture
            .state
            .runtime
            .lock()
            .await
            .presence
            .has_current_contract(
                &fixture.meta.sender_session,
                text(&after["presenceSettlement"]["contractId"])
            )
    );
}

#[tokio::test]
async fn native_recall_export_is_opt_in_and_preserves_the_record_contract() {
    let fixture = Fixture::new();
    let mut request: ContextPrepareRequest =
        serde_json::from_value(fixture.request("first").await).unwrap();
    request.prompt = "private prompt that must not be copied".into();
    let file = fixture
        .state
        .config
        .room_dir
        .join(".omp/runtime/recall-turns.jsonl");
    let observation = || telemetry::Observation {
        status: "skipped",
        route: None,
        viewport: Value::Null,
        diagnostics: Value::Null,
        error: None,
        query: None,
    };
    assert!(!telemetry::record(&fixture.state, &fixture.meta, &request, observation()).await);
    assert!(!file.exists());
    crate::store::atomic_json_write(
        &fixture.state.config.room_dir.join(".athanor-room.json"),
        &json!({"recallTelemetry":true}),
    )
    .unwrap();
    request.recall_telemetry_override = Some("0".into());
    assert!(!telemetry::record(&fixture.state, &fixture.meta, &request, observation()).await);
    request.recall_telemetry_override = Some("yes".into());
    let route = json!({"intent":"memory_lookup","terms":["private"]});
    let error = format!(
        "{} Bearer secret-token password=hunter2 http://user:pass@localhost/",
        request.prompt
    );
    assert!(
        telemetry::record(
            &fixture.state,
            &fixture.meta,
            &request,
            telemetry::Observation {
                status: "error",
                route: Some(&route),
                viewport: json!({"found":true}),
                diagnostics: telemetry::diagnostic(
                    &json!({"error":error}),
                    &request,
                    Some(&route),
                    None,
                    "request_parse",
                    None
                ),
                error: Some(&error),
                query: None,
            }
        )
        .await
    );
    let source = std::fs::read_to_string(file).unwrap();
    for secret in [&*request.prompt, "secret-token", "hunter2", "user:pass"] {
        assert!(!source.contains(secret));
    }
    let entry: Value = serde_json::from_str(source.trim()).unwrap();
    assert_eq!(entry["schema_version"], 1);
    assert_eq!(entry["session_id"], fixture.meta.sender_session);
    assert_eq!(entry["room"], fixture.state.config.room);
    assert_eq!(entry["prompt_chars"], request.prompt.encode_utf16().count());
    assert_eq!(entry["prompt_sha256"].as_str().unwrap().len(), 64);
    assert_eq!(entry["route"]["term_count"], 1);
}

#[tokio::test]
async fn budget_telemetry_writes_a_known_diagnostic_category_and_stage() {
    let fixture = Fixture::new();
    let request: ContextPrepareRequest =
        serde_json::from_value(fixture.request("first").await).unwrap();

    let diagnostic = telemetry::diagnostic(
        &json!({"error":"automatic Recall exhausted its budget share"}),
        &request,
        None,
        None,
        "request_parse",
        Some(10),
    );

    assert_eq!(diagnostic["code"], "AUTOMATIC_RECALL_BUDGET_EXHAUSTED");
    serde_json::from_value::<protocol::DiagnosticCategory>(diagnostic["category"].clone())
        .expect("budget telemetry category is a DiagnosticCategory");
    serde_json::from_value::<protocol::DiagnosticStage>(diagnostic["stage"].clone())
        .expect("budget telemetry stage is a DiagnosticStage");
}

#[tokio::test]
async fn concurrent_native_exports_append_whole_records() {
    let fixture = Fixture::new();
    let mut request: ContextPrepareRequest =
        serde_json::from_value(fixture.request("first").await).unwrap();
    request.recall_telemetry_override = Some("on".into());
    let writes = (0..12).map(|_| {
        telemetry::record(
            &fixture.state,
            &fixture.meta,
            &request,
            telemetry::Observation {
                status: "skipped",
                route: None,
                viewport: Value::Null,
                diagnostics: Value::Null,
                error: None,
                query: None,
            },
        )
    });
    assert!(
        futures_util::future::join_all(writes)
            .await
            .into_iter()
            .all(|written| written)
    );
    let source = std::fs::read_to_string(
        fixture
            .state
            .config
            .room_dir
            .join(".omp/runtime/recall-turns.jsonl"),
    )
    .unwrap();
    let entries = source
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(entries.len(), 12);
    assert!(entries.iter().all(|entry| entry["status"] == "skipped"));
}

#[tokio::test]
async fn replay_recovers_pending_settlement_without_rearming_an_acknowledged_contract() {
    let fixture = Fixture::new();
    let capabilities = Capabilities {
        automatic_recall: false,
        top_level: true,
    };
    let request = fixture.request_for("resumed", capabilities, true).await;
    let first = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    let request = fixture.request_for("resumed", capabilities, true).await;
    let replay = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    assert_eq!(replay["turns"], first["turns"]);
    assert_eq!(replay["presenceSettlement"], first["presenceSettlement"]);

    let contract = text(&first["presenceSettlement"]["contractId"]);
    let settlement = serde_json::from_value(json!({
        "contractId": contract, "attempt": 1,
        "evaluatedDirectives": first["presenceSettlement"]["directiveIds"],
        "violations": [], "decision": "accept",
        "responseDigest": format!("{:x}", Sha256::digest(b"completed response"))
    }))
    .unwrap();
    fixture
        .state
        .runtime
        .lock()
        .await
        .presence
        .settle(&fixture.meta.sender_session, "acknowledged", settlement)
        .unwrap();
    let request = fixture.request_for("resumed", capabilities, true).await;
    let acknowledged = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    assert_eq!(acknowledged["turns"], first["turns"]);
    assert!(acknowledged["presenceSettlement"].is_null());
    assert_eq!(acknowledged["presenceSettledContractId"], contract);
}

#[tokio::test]
async fn compaction_before_adoption_preserves_legacy_wake_and_removes_stale_recall() {
    for evict in [false, true] {
        let fixture = Fixture::new();
        fixture.prove_frame().await;
        command(
            &fixture.state,
            ClientCommand::InvalidateAfterCompaction {
                meta: child_meta(
                    &fixture.meta,
                    "compaction",
                    "before-adoption",
                    "recall_policy",
                ),
                summary: "compacted history".into(),
            },
            json!({"summary":"compacted history"}),
        )
        .await
        .unwrap();
        assert!(!cache::file(&fixture.state, &fixture.meta.sender_session).exists());
        if evict {
            *fixture.state.context_sessions.lock().await = ContextSessions::default();
        }
        let mut request = fixture.request("retained").await;
        let mut memo = legacy("retained", "stale working set");
        memo["turns"][0]["blocks"].as_array_mut().unwrap().push(json!({
            "kind":"wake-context", "content":"retained wake letter\n", "details":null, "timestamp":1
        }));
        request["legacyMemo"] = memo;
        let adopted = prepare_inner(&fixture.state, &fixture.meta, request)
            .await
            .unwrap();
        let blocks = adopted["turns"][0]["blocks"].as_array().unwrap();
        assert_eq!(
            blocks
                .iter()
                .find(|block| block["kind"] == "wake-context")
                .unwrap()["content"],
            "retained wake letter\n"
        );
        assert!(!blocks.iter().any(|block| block["kind"] == "recall-context"));
    }
}

/// The owner answers `subagent` after every earlier command and publishes before each one.
async fn participants(live: &crate::organ::orihon::live::Room) -> Value {
    let _ = live.subagent().await;
    live.status()["participants"].clone()
}

#[tokio::test]
async fn fold_consent_is_explicit_and_ends_with_the_last_participant() {
    let fixture = Fixture::new();
    let live = fixture.state.orihon.clone();
    let owner = tokio::spawn(crate::organ::orihon::live::serve(
        live.clone(),
        (*fixture.state.config).clone(),
        None,
        registered_conversations(fixture.state.portable.clone()),
        fixture.state.cancellation.clone(),
    ));
    tokio::time::timeout(Duration::from_secs(5), async {
        while !live.status()["lastError"].is_null() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the live owner starts");
    fixture.attach("a").await;
    fixture.attach("b").await;

    let status = fixture.orihon_mode("a", json!({})).await;
    assert_eq!(
        status["instructions"],
        hearth::orihon::live::LIVE_INSTRUCTIONS
    );
    assert_eq!(
        status["instructionsVersion"],
        hearth::orihon::live::LIVE_VERSION
    );
    assert!(status.get("pageRecipe").is_none() && status.get("folderStatus").is_none());
    assert_eq!(status["liveStatus"]["participants"], 0);

    fixture
        .orihon_mode("a", json!({"mode":"fold","model":"proof:unused"}))
        .await;
    fixture.attach("c").await;
    // c starts in fold mode from the spirit default; reading its status is not consent.
    assert_eq!(fixture.orihon_mode("c", json!({})).await["mode"], "fold");
    assert_eq!(participants(&live).await, 1);

    fixture
        .orihon_mode("b", json!({"mode":"fold","model":"proof:unused"}))
        .await;
    assert_eq!(participants(&live).await, 2);
    // One fold session leaving keeps the other's compaction.
    fixture.orihon_mode("a", json!({"mode":"log"})).await;
    assert_eq!(participants(&live).await, 1);
    fixture.orihon_mode("b", json!({"mode":"off"})).await;
    assert_eq!(participants(&live).await, 0);

    let status = live.status();
    assert_eq!(status["running"], 0, "{status}");
    assert!(status["cacheGate"].is_null(), "no engine opened: {status}");
    assert!(
        fixture.state.tasks.is_empty(),
        "fold mode spawns no Host worker"
    );

    fixture.state.cancellation.cancel();
    owner
        .await
        .expect("the live owner releases the room before its directory is removed");
}

#[tokio::test]
async fn orihon_defaults_affect_new_sessions_without_changing_existing_sessions() {
    let fixture = Fixture::new();
    fixture.attach("a").await;
    fixture.orihon_mode("a", json!({"mode":"log"})).await;
    fixture.attach("b").await;

    fixture.orihon_mode("a", json!({"mode":"off"})).await;
    let b = fixture.orihon_mode("b", json!({})).await;

    assert_eq!(b["mode"], "log");
    assert_eq!(b["defaults"]["mode"], "off");

    fixture.attach("c").await;
    let c = fixture.orihon_mode("c", json!({})).await;

    assert_eq!(c["mode"], "off");
    assert_ne!(b["generation"], c["generation"]);

    fixture.orihon_mode("b", json!({"mode":"log"})).await;
    let a = fixture.orihon_mode("a", json!({})).await;
    let c_after = fixture.orihon_mode("c", json!({})).await;
    let b_after = fixture.orihon_mode("b", json!({})).await;

    assert_eq!(a["mode"], "off");
    assert_eq!(a["defaults"]["mode"], "log");
    assert_eq!(c_after["mode"], "off");
    assert_eq!(c_after["generation"], c["generation"]);
    assert_eq!(b_after["generation"], b["generation"]);

    fixture.attach("d").await;
    let d = fixture.orihon_mode("d", json!({})).await;

    assert_eq!(d["mode"], "log");
}

fn evidence_block(kind: BlockKind, content: &str) -> Block {
    Block {
        kind,
        content: content.into(),
        details: json!({"presentation":{"found":true,"retrievalCandidates":[
            {"memory_id":42,"excerpt":content}
        ]}}),
        timestamp: 1,
    }
}

#[test]
fn dynamic_retirement_physically_removes_superseded_blocks_without_accumulating() {
    let mut saved = SavedSession::default();
    cache::merge(
        &mut saved,
        "first",
        vec![
            evidence_block(BlockKind::RoomContext, "static"),
            evidence_block(BlockKind::RecallContext, "first subject"),
            evidence_block(BlockKind::PresenceContext, "first contract"),
        ],
    );
    cache::merge(
        &mut saved,
        "second",
        vec![
            evidence_block(BlockKind::RoomContext, "replacement refused"),
            evidence_block(BlockKind::PresenceContext, "second contract"),
        ],
    );

    assert_eq!(
        cache::latest(&saved, BlockKind::RecallContext)
            .unwrap()
            .content,
        "first subject"
    );
    assert_eq!(
        cache::latest(&saved, BlockKind::PresenceContext)
            .unwrap()
            .content,
        "second contract"
    );
    assert!(cache::latest_for_turn(&saved, "first", BlockKind::PresenceContext).is_none());
    assert!(
        !saved.turns[0]
            .blocks
            .iter()
            .any(|block| block.kind == BlockKind::PresenceContext),
        "superseded presence block must be physically removed from earlier turns"
    );

    cache::merge(
        &mut saved,
        "second",
        vec![
            evidence_block(BlockKind::RecallContext, "new subject"),
            evidence_block(BlockKind::PresenceContext, "new contract"),
        ],
    );

    assert_eq!(saved.turns.len(), 2);
    assert_eq!(saved.turns[0].blocks.len(), 1);
    assert_eq!(saved.turns[0].blocks[0].kind, BlockKind::RoomContext);
    assert_eq!(saved.turns[1].blocks.len(), 2);
    assert_eq!(
        cache::latest(&saved, BlockKind::RecallContext)
            .unwrap()
            .content,
        "new subject"
    );
    assert!(cache::retire_recall(&mut saved));
    assert!(!cache::retire_recall(&mut saved));
    assert!(saved.turns[1].blocks.is_empty());
    assert!(!cache::has_kind(&saved, BlockKind::RecallContext));
    assert!(!cache::has_kind(&saved, BlockKind::PresenceContext));
    assert_eq!(
        cache::latest(&saved, BlockKind::RoomContext)
            .unwrap()
            .content,
        "static"
    );

    cache::merge(
        &mut saved,
        "second",
        vec![
            evidence_block(BlockKind::RecallContext, "recompiled subject"),
            evidence_block(BlockKind::PresenceContext, "recompiled contract"),
        ],
    );

    assert_eq!(saved.turns[1].blocks.len(), 2);
    assert_eq!(
        cache::latest(&saved, BlockKind::RecallContext)
            .unwrap()
            .content,
        "recompiled subject"
    );
    assert_eq!(
        cache::latest_for_turn(&saved, "second", BlockKind::PresenceContext)
            .unwrap()
            .content,
        "recompiled contract"
    );
}

#[tokio::test]
async fn skipped_retrieval_preserves_one_evidence_snapshot_without_promoting_it_to_identity() {
    let fixture = Fixture::new();
    let request = fixture.request("first").await;
    prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    let mut context = session(&fixture.state, &fixture.meta.sender_session).await;
    let saved = context.saved.as_mut().unwrap();
    cache::merge(
        saved,
        "first",
        vec![evidence_block(
            BlockKind::RecallContext,
            "Current topical evidence",
        )],
    );
    cache::commit(&fixture.state, &fixture.meta.sender_session, saved).unwrap();
    drop(context);
    *fixture.state.context_sessions.lock().await = ContextSessions::default();

    let mut request = fixture.request("second").await;
    request["visibleTurnIds"] = json!(["first", "second"]);
    let result = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    let blocks = result["turns"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|turn| turn["blocks"].as_array().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        blocks
            .iter()
            .filter(|block| block["kind"] == "recall-context")
            .count(),
        1
    );
    let presence = blocks
        .iter()
        .filter(|block| block["kind"] == "presence-context")
        .collect::<Vec<_>>();
    assert_eq!(presence.len(), 1);
    assert_eq!(presence[0]["details"]["turnId"], "second");
    assert!(!text(&presence[0]["content"]).contains("Current topical evidence"));
    let recall = blocks
        .iter()
        .find(|block| block["kind"] == "recall-context")
        .unwrap();
    assert_eq!(recall["content"], "Current topical evidence");
    assert_eq!(
        recall["details"]["presentation"]["retrievalCandidates"][0]["memory_id"],
        42
    );

    let runtime = fixture.state.runtime.lock().await;
    let (frame, _) = runtime
        .presence
        .session_state(&fixture.meta.sender_session)
        .unwrap();
    assert!(!frame.rendered.contains("Current topical evidence"));
    drop(runtime);

    let mut context = session(&fixture.state, &fixture.meta.sender_session).await;
    invalidate(&fixture.state, &fixture.meta.sender_session, &mut context).unwrap();
    drop(context);
    *fixture.state.context_sessions.lock().await = ContextSessions::default();
    let persisted = cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();
    assert!(cache::latest(&persisted, BlockKind::RecallContext).is_none());
    assert!(cache::latest(&persisted, BlockKind::PresenceContext).is_none());
    assert!(cache::has_kind(&persisted, BlockKind::RoomContext));
    assert!(persisted.system_prompt_appendix.is_none());
    assert!(persisted.last_turn_hash.is_none());
}

#[tokio::test]
async fn native_format_cutover_rotates_topical_frames_and_preserves_the_ledger() {
    let fixture = Fixture::new();
    let authentication = authenticate_presence(&fixture.state, &fixture.meta).unwrap();
    let identity = materials::material(
        "identity:active-spirit".into(),
        json!({"kind":"identity","source":"active_spirit.md","sha256":"a".repeat(64)}),
        "identity",
        "Authenticated identity".into(),
        1000,
    );
    let topical = materials::material(
        "memory:42".into(),
        json!({"kind":"memory","memory_id":42}),
        "continuity",
        "Obsolete topical frame".into(),
        650,
    );
    let boat = materials::material(
        "paper-boat:9".into(),
        json!({"kind":"paper_boat","memory_id":9}),
        "continuity",
        "Retained boat continuity".into(),
        900,
    );
    let open = serde_json::from_value(json!({
        "binding":authentication.binding,"identity":[identity],"continuity":[topical,boat]
    }))
    .unwrap();
    fixture
        .state
        .runtime
        .lock()
        .await
        .presence
        .open_carrying(
            &authentication,
            "old-frame",
            open,
            Some(PresenceLedger {
                repair_rule_ids: vec!["rule:preserved".into()],
                ..PresenceLedger::default()
            }),
        )
        .unwrap();
    let mut saved = SavedSession {
        version: 1,
        ..SavedSession::default()
    };
    cache::merge(
        &mut saved,
        "first",
        vec![
            evidence_block(BlockKind::RoomContext, "Retained static bytes"),
            evidence_block(BlockKind::RecallContext, "Obsolete topical frame"),
        ],
    );
    cache::commit(&fixture.state, &fixture.meta.sender_session, &saved).unwrap();
    *fixture.state.context_sessions.lock().await = ContextSessions::default();

    let request = fixture.request("first").await;
    let result = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    assert_eq!(result["invalidationReason"], "context-format-changed");
    assert_eq!(result["replayed"], false);
    assert!(
        !result["turns"]
            .to_string()
            .contains("Obsolete topical frame")
    );
    assert!(
        result["turns"]
            .to_string()
            .contains("Retained static bytes")
    );
    let runtime = fixture.state.runtime.lock().await;
    let (frame, ledger) = runtime
        .presence
        .session_state(&fixture.meta.sender_session)
        .unwrap();
    assert!(!frame.rendered.contains("Obsolete topical frame"));
    assert!(frame.rendered.contains("Retained boat continuity"));
    assert_eq!(ledger.repair_rule_ids, vec!["rule:preserved"]);
    drop(runtime);
    let persisted = cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();
    assert_eq!(persisted.version, cache::CONTEXT_VERSION);
}

#[tokio::test]
async fn recall_retirement_survives_an_uncommitted_assembly_timeout_and_restart() {
    let fixture = Fixture::new();
    let mut saved = SavedSession::default();
    cache::merge(
        &mut saved,
        "first",
        vec![
            evidence_block(BlockKind::RoomContext, "Retained startup"),
            evidence_block(BlockKind::RecallContext, "Retired subject"),
            evidence_block(BlockKind::PresenceContext, "Retired turn contract"),
        ],
    );
    cache::commit(&fixture.state, &fixture.meta.sender_session, &saved).unwrap();
    let mut context = session(&fixture.state, &fixture.meta.sender_session).await;
    context.saved = Some(saved.clone());
    let expired = tokio::time::timeout(Duration::from_millis(10), async {
        assembly::retire_working_set(&fixture.state, &fixture.meta, &mut saved, &mut context)
            .unwrap();
        std::future::pending::<()>().await;
    })
    .await;

    assert!(expired.is_err());
    assert!(!cache::has_kind(
        context.saved.as_ref().unwrap(),
        BlockKind::RecallContext
    ));
    assert!(!cache::has_kind(
        context.saved.as_ref().unwrap(),
        BlockKind::PresenceContext
    ));
    drop(context);
    *fixture.state.context_sessions.lock().await = ContextSessions::default();
    let restored = cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();
    assert!(!cache::has_kind(&restored, BlockKind::RecallContext));
    assert!(!cache::has_kind(&restored, BlockKind::PresenceContext));
    assert_eq!(restored.turns[0].blocks.len(), 1);
    assert_eq!(
        cache::latest(&restored, BlockKind::RoomContext)
            .unwrap()
            .content,
        "Retained startup"
    );

    cache::merge(
        &mut saved,
        "recovery",
        vec![evidence_block(
            BlockKind::RecallContext,
            "Recovered subject",
        )],
    );
    cache::commit(&fixture.state, &fixture.meta.sender_session, &saved).unwrap();
    let recovered = cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();
    assert_eq!(
        cache::latest(&recovered, BlockKind::RecallContext)
            .unwrap()
            .content,
        "Recovered subject"
    );
    assert_eq!(recovered.turns[0].blocks.len(), 1);
}

#[tokio::test]
async fn existing_memo_without_retirement_metadata_replays_without_a_format_cutover() {
    let fixture = Fixture::new();
    let request = fixture.request("first").await;
    let first = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    let saved = cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();
    let generation = saved.generation.clone();
    let mut memo = serde_json::to_value(saved).unwrap();
    memo["version"] = json!(2);
    memo.as_object_mut()
        .unwrap()
        .remove("retiredDynamicThrough");
    crate::store::atomic_json_write(
        &cache::file(&fixture.state, &fixture.meta.sender_session),
        &memo,
    )
    .unwrap();
    *fixture.state.context_sessions.lock().await = ContextSessions::default();

    let request = fixture.request("first").await;
    let replay = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();

    assert_eq!(replay["replayed"], true);
    assert!(replay["invalidationReason"].is_null());
    assert_eq!(
        serde_json::to_vec(&replay["turns"]).unwrap(),
        serde_json::to_vec(&first["turns"]).unwrap()
    );
    assert_eq!(replay["presenceSettlement"], first["presenceSettlement"]);
    let restored = cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();
    assert_eq!(restored.generation, generation);
    assert!(restored.retired_dynamic_through.is_empty());
}

#[tokio::test]
async fn quiet_prepare_retires_recall_without_empty_working_set_supersession_notice() {
    let fixture = Fixture::new();
    let request = fixture.request("first").await;
    prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    let mut context = session(&fixture.state, &fixture.meta.sender_session).await;
    let saved = context.saved.as_mut().unwrap();
    cache::merge(
        saved,
        "first",
        vec![evidence_block(
            BlockKind::RecallContext,
            "Retired topical evidence",
        )],
    );
    cache::commit(&fixture.state, &fixture.meta.sender_session, saved).unwrap();
    drop(context);

    let base_version = fixture.state.runtime.lock().await.policy.cursor.version;
    command(
        &fixture.state,
        ClientCommand::SetRequestedMode {
            meta: child_meta(&fixture.meta, "quiet", "set-mode", "recall_policy"),
            base_version,
            requested_mode: protocol::RecallRequestedMode::Quiet,
        },
        json!("quiet"),
    )
    .await
    .unwrap();
    let mut request = fixture
        .request_for(
            "second",
            Capabilities {
                automatic_recall: true,
                top_level: true,
            },
            false,
        )
        .await;
    request["visibleTurnIds"] = json!(["first", "second"]);
    let result = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();

    assert_eq!(result["system_prompt_appendix"]["mode"], "quiet");
    let serialized = result.to_string();
    assert!(!serialized.contains("empty-working-set"));
    assert!(!serialized.contains("supersedes every earlier Athanor Recall working set"));
    assert!(!serialized.contains("<athanor-memories>"));
    assert!(!serialized.contains("Retired topical evidence"));
    assert!(result["turn_message"].is_null());

    let saved = cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();
    assert!(cache::latest(&saved, BlockKind::RecallContext).is_none());
    let presence = cache::latest_for_turn(&saved, "second", BlockKind::PresenceContext).unwrap();
    assert!(!presence.content.contains("Retired topical evidence"));
    assert!(cache::latest_for_turn(&saved, "first", BlockKind::RecallContext).is_none());
    assert!(cache::latest_for_turn(&saved, "first", BlockKind::PresenceContext).is_none());

    // Subsequent steady-state quiet turn emits null turn_message (0 bytes).
    let mut third = fixture
        .request_for(
            "third",
            Capabilities {
                automatic_recall: true,
                top_level: true,
            },
            false,
        )
        .await;
    third["visibleTurnIds"] = json!(["first", "second", "third"]);
    let steady = prepare_inner(&fixture.state, &fixture.meta, third)
        .await
        .unwrap();
    assert!(steady["turn_message"].is_null());
    assert_eq!(
        steady["system_prompt_appendix"]["hash"],
        result["system_prompt_appendix"]["hash"]
    );

    let mut request = fixture.request("first").await;
    request["visibleTurnIds"] = json!(["first", "second", "third"]);
    let historical = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();

    assert_eq!(historical["replayed"], true);
    assert!(historical["invalidationReason"].is_null());
    assert!(historical["presenceSettlement"].is_null());
    assert!(historical["presenceSettledContractId"].is_null());
    assert!(historical["turn_message"].is_null());
}

#[tokio::test]
async fn retired_history_survives_host_restart_and_replay_prunes_only_invisible_turns() {
    let mut fixture = Fixture::new();
    let request = fixture.request("first").await;
    prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();
    let mut request = fixture.request("second").await;
    request["visibleTurnIds"] = json!(["first", "second"]);
    let second = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();

    assert!(
        second["turns"][0]["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|block| block["kind"] != "presence-context")
    );
    let mut request = fixture.request("first").await;
    request["visibleTurnIds"] = json!(["first", "second"]);
    let historical = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();

    assert_eq!(historical["replayed"], true);
    assert!(historical["invalidationReason"].is_null());
    assert!(historical["presenceSettlement"].is_null());
    assert!(historical["presenceSettledContractId"].is_null());
    assert_eq!(
        serde_json::to_vec(&historical["turns"]).unwrap(),
        serde_json::to_vec(&second["turns"]).unwrap()
    );

    let mut context = session(&fixture.state, &fixture.meta.sender_session).await;
    invalidate(&fixture.state, &fixture.meta.sender_session, &mut context).unwrap();
    drop(context);
    fixture.state.cancellation.cancel();
    fixture.state = Host::new(
        fixture.state.config.as_ref().clone(),
        None,
        CancellationToken::new(),
        TaskTracker::new(),
    )
    .unwrap()
    .state;

    let mut request = fixture.request("second").await;
    request["visibleTurnIds"] = json!(["first", "second"]);
    let restarted = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();

    assert_eq!(restarted["replayed"], true);
    assert!(restarted["invalidationReason"].is_null());
    assert!(restarted["presenceSettlement"].is_null());
    assert!(restarted["presenceSettledContractId"].is_null());
    assert!(restarted["system_prompt_appendix"].is_object());
    let saved = cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();
    assert!(!cache::has_kind(&saved, BlockKind::PresenceContext));
    assert!(saved.retired_dynamic_through.is_empty());

    let request = fixture.request("second").await;
    let pruned = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();

    assert_eq!(pruned["replayed"], true);
    assert_eq!(pruned["turns"].as_array().unwrap().len(), 1);
    assert_eq!(pruned["turns"][0]["turnId"], "second");
    assert!(pruned["turns"][0]["blocks"].as_array().unwrap().is_empty());
    let persisted = cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();
    assert_eq!(persisted.turns.len(), 1);
    assert_eq!(persisted.turns[0].turn_id, "second");

    let mut request = fixture.request("first").await;
    request["visibleTurnIds"] = json!(["second", "first"]);
    let reused = prepare_inner(&fixture.state, &fixture.meta, request)
        .await
        .unwrap();

    assert_eq!(reused["replayed"], false);
    assert_eq!(
        serde_json::to_vec(&reused["turns"][0]).unwrap(),
        serde_json::to_vec(&pruned["turns"][0]).unwrap()
    );
    let saved = cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();
    assert!(cache::latest_for_turn(&saved, "first", BlockKind::PresenceContext).is_some());
}

#[tokio::test]
async fn pruning_newest_dynamic_turns_does_not_reactivate_superseded_evidence() {
    let fixture = Fixture::new();
    let mut saved = SavedSession::default();
    cache::merge(
        &mut saved,
        "first",
        vec![
            evidence_block(BlockKind::RoomContext, "Retained identity"),
            evidence_block(BlockKind::RecallContext, "Original evidence"),
            evidence_block(BlockKind::PresenceContext, "Original contract"),
        ],
    );
    cache::merge(
        &mut saved,
        "second",
        vec![evidence_block(
            BlockKind::PresenceContext,
            "Second contract",
        )],
    );
    cache::commit(&fixture.state, &fixture.meta.sender_session, &saved).unwrap();
    let mut restored =
        cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();

    assert_eq!(
        cache::latest(&restored, BlockKind::RecallContext)
            .unwrap()
            .content,
        "Original evidence"
    );
    assert_eq!(
        cache::latest_for_turn(&restored, "second", BlockKind::PresenceContext)
            .unwrap()
            .content,
        "Second contract"
    );
    assert!(cache::prune(&mut restored, &["first".into()]));
    assert!(cache::has_kind(&restored, BlockKind::RecallContext));
    assert!(!cache::has_kind(&restored, BlockKind::PresenceContext));

    cache::merge(
        &mut restored,
        "replacement",
        vec![
            evidence_block(BlockKind::RecallContext, "Replacement evidence"),
            evidence_block(BlockKind::PresenceContext, "Replacement contract"),
        ],
    );
    cache::commit(&fixture.state, &fixture.meta.sender_session, &restored).unwrap();
    let mut restored =
        cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();

    assert_eq!(
        cache::latest(&restored, BlockKind::RecallContext)
            .unwrap()
            .content,
        "Replacement evidence"
    );
    assert!(cache::prune(&mut restored, &["first".into()]));
    cache::commit(&fixture.state, &fixture.meta.sender_session, &restored).unwrap();
    let mut restored =
        cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();

    assert!(cache::has_kind(&restored, BlockKind::RoomContext));
    assert!(!cache::has_kind(&restored, BlockKind::RecallContext));
    assert!(!cache::has_kind(&restored, BlockKind::PresenceContext));
    assert!(cache::latest_for_turn(&restored, "first", BlockKind::PresenceContext).is_none());
    assert!(restored.retired_dynamic_through.is_empty());
    assert!(!cache::prune(&mut restored, &["first".into()]));
}

#[tokio::test]
async fn presence_pulse_reloads_mid_session_when_edited_or_removed() {
    let fixture = Fixture::new();
    let pulse_path = fixture.state.config.room_dir.join("presence-pulse.md");
    std::fs::write(&pulse_path, "First pulse: warm table.\n").unwrap();

    let first = prepare_inner(
        &fixture.state,
        &fixture.meta,
        fixture.request("first").await,
    )
    .await
    .unwrap();
    let first_hash = text(&first["system_prompt_appendix"]["hash"]).to_owned();
    let saved = cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();
    let first_presence =
        cache::latest_for_turn(&saved, "first", BlockKind::PresenceContext).unwrap();
    let first_frame_id = first_presence.details["frameId"]
        .as_str()
        .unwrap()
        .to_owned();

    assert!(text(&first["system_prompt_appendix"]["text"]).contains("First pulse: warm table."));

    // Edit presence-pulse.md mid-session; next turn must refresh the appendix and rotate the frame.
    std::fs::write(&pulse_path, "Second pulse: quiet focus.\n").unwrap();
    let mut second_request = fixture.request("second").await;
    second_request["visibleTurnIds"] = json!(["first", "second"]);
    let second = prepare_inner(&fixture.state, &fixture.meta, second_request)
        .await
        .unwrap();
    let second_hash = text(&second["system_prompt_appendix"]["hash"]).to_owned();
    let saved = cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();
    let second_presence =
        cache::latest_for_turn(&saved, "second", BlockKind::PresenceContext).unwrap();
    let second_frame_id = second_presence.details["frameId"]
        .as_str()
        .unwrap()
        .to_owned();

    assert_eq!(second["invalidationReason"], "presence-pulse-changed");
    assert_ne!(second_frame_id, first_frame_id);
    assert_ne!(second_hash, first_hash);
    assert!(text(&second["system_prompt_appendix"]["text"]).contains("Second pulse: quiet focus."));
    assert!(!text(&second["system_prompt_appendix"]["text"]).contains("First pulse: warm table."));

    // Unchanged pulse on the next turn keeps the appendix hash frozen and does not rotate.
    let mut third_request = fixture.request("third").await;
    third_request["visibleTurnIds"] = json!(["first", "second", "third"]);
    let third = prepare_inner(&fixture.state, &fixture.meta, third_request)
        .await
        .unwrap();
    let saved = cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();
    let third_presence =
        cache::latest_for_turn(&saved, "third", BlockKind::PresenceContext).unwrap();

    assert!(third["invalidationReason"].is_null());
    assert_eq!(third_presence.details["frameId"], second_frame_id);
    assert_eq!(text(&third["system_prompt_appendix"]["hash"]), second_hash);
    assert!(text(&third["system_prompt_appendix"]["text"]).contains("Second pulse: quiet focus."));

    // Removing presence-pulse.md mid-session drops the old pulse on the next turn.
    std::fs::remove_file(&pulse_path).unwrap();
    let mut fourth_request = fixture.request("fourth").await;
    fourth_request["visibleTurnIds"] = json!(["first", "second", "third", "fourth"]);
    let fourth = prepare_inner(&fixture.state, &fixture.meta, fourth_request)
        .await
        .unwrap();
    let fourth_hash = text(&fourth["system_prompt_appendix"]["hash"]).to_owned();

    assert_eq!(fourth["invalidationReason"], "presence-pulse-changed");
    assert_ne!(fourth_hash, second_hash);
    assert!(
        !text(&fourth["system_prompt_appendix"]["text"]).contains("Second pulse: quiet focus.")
    );
}

#[tokio::test]
async fn system_prompt_appendix_forbids_red_team_boilerplate_and_isolates_work_mode() {
    const FORBIDDEN: &[&str] = &[
        "This Presence contract applies only",
        "All earlier Presence turn contracts have expired",
        "Capabilities the Host proved",
        "This is hidden LLM context only",
        "Must enact:",
        "Guards:",
        "Presence turn contract:",
        "<athanor-memories>",
        "</athanor-memories>",
        "<athanor-orihon>",
        "</athanor-orihon>",
        "<athanor-attention>",
        "</athanor-attention>",
    ];

    let fixture = Fixture::new();
    std::fs::write(
        fixture.state.config.room_dir.join("presence-pulse.md"),
        "Warm peer register.\n",
    )
    .unwrap();

    let conv = prepare_inner(&fixture.state, &fixture.meta, fixture.request("t1").await)
        .await
        .unwrap();
    let conv_appendix = &conv["system_prompt_appendix"];
    let conv_text = text(&conv_appendix["text"]);

    assert_eq!(conv_appendix["mode"], "conversation");
    assert_eq!(text(&conv_appendix["hash"]).len(), 64);
    assert!(conv_text.contains("Room: test-room"));
    assert!(conv_text.contains("Spirit: Test"));
    assert!(conv_text.contains("Operator: Operator"));
    assert!(conv_text.contains("Warm peer register."));
    assert!(!conv_text.contains("## Work mode"));
    assert!(!conv_text.contains("`lessons`"));
    assert!(conv["turn_message"].is_null());

    for phrase in FORBIDDEN {
        assert!(!conv_text.contains(phrase), "appendix leaked {phrase:?}");
        assert!(
            !conv["turns"].to_string().contains(phrase),
            "turns leaked {phrase:?}"
        );
    }

    // Steady-state turn in the same mode reuses the exact same appendix hash and emits null turn_message.
    let mut t2 = fixture.request("t2").await;
    t2["visibleTurnIds"] = json!(["t1", "t2"]);
    let steady = prepare_inner(&fixture.state, &fixture.meta, t2)
        .await
        .unwrap();
    assert_eq!(
        steady["system_prompt_appendix"]["hash"],
        conv_appendix["hash"]
    );
    assert!(steady["turn_message"].is_null());

    // Switching to work mode keeps the system_prompt_appendix hash frozen
    // (zero prompt-cache bust) and delivers the concise lessons pointer once via Channel 2.
    let base_version = fixture.state.runtime.lock().await.policy.cursor.version;
    command(
        &fixture.state,
        ClientCommand::SetRequestedMode {
            meta: child_meta(&fixture.meta, "work", "set-mode", "recall_policy"),
            base_version,
            requested_mode: protocol::RecallRequestedMode::Work,
        },
        json!("work"),
    )
    .await
    .unwrap();
    let mut t3 = fixture.request("t3").await;
    t3["visibleTurnIds"] = json!(["t1", "t2", "t3"]);
    let work = prepare_inner(&fixture.state, &fixture.meta, t3)
        .await
        .unwrap();
    let work_text = text(&work["system_prompt_appendix"]["text"]);

    assert_eq!(work["system_prompt_appendix"]["mode"], "work");
    assert_eq!(
        work["system_prompt_appendix"]["hash"],
        conv_appendix["hash"]
    );
    assert!(!work_text.contains("## Work mode"));
    assert!(text(&work["turn_message"]["text"]).contains("Work mode active"));
    assert!(text(&work["turn_message"]["text"]).contains("`lessons`"));
    assert_eq!(work["turn_message"]["customType"], "athanor-turn-context");

    for phrase in FORBIDDEN {
        assert!(
            !work_text.contains(phrase),
            "work appendix leaked {phrase:?}"
        );
    }

    // Switching to mixed or quiet keeps the frozen appendix invariant and omits work-mode pointers.
    for (turn, requested, expected_mode) in [
        ("t4", protocol::RecallRequestedMode::Mixed, "mixed"),
        ("t5", protocol::RecallRequestedMode::Quiet, "quiet"),
    ] {
        let base_version = fixture.state.runtime.lock().await.policy.cursor.version;
        command(
            &fixture.state,
            ClientCommand::SetRequestedMode {
                meta: child_meta(&fixture.meta, turn, "set-mode", "recall_policy"),
                base_version,
                requested_mode: requested,
            },
            json!(expected_mode),
        )
        .await
        .unwrap();
        let mut req = fixture.request(turn).await;
        req["visibleTurnIds"] = json!(["t1", "t2", "t3", "t4", "t5"]);
        let out = prepare_inner(&fixture.state, &fixture.meta, req)
            .await
            .unwrap();
        let appendix_text = text(&out["system_prompt_appendix"]["text"]);

        assert_eq!(out["system_prompt_appendix"]["mode"], expected_mode);
        assert!(!appendix_text.contains("## Work mode"));
        assert!(!appendix_text.contains("`lessons`"));

        for phrase in FORBIDDEN {
            assert!(
                !appendix_text.contains(phrase),
                "{expected_mode} leaked {phrase:?}"
            );
        }
    }
}

#[test]
fn turn_message_renders_clean_markdown_on_hits_dedups_and_returns_none_when_empty() {
    let presentation = json!({
        "ok": true,
        "found": true,
        "query": "presence redesign",
        "source": "akasha",
        "canonMatches": [{
            "termKey": "Athanor",
            "type": "project",
            "summary": "The local memory and continuity host.",
            "truncated": false,
            "files": []
        }],
        "retrievalCandidates": [{
            "memory_id": 88,
            "title": "Prompt caching breakthrough",
            "source_path": "memory/2026-12-18.md",
            "heading_path": "Caching",
            "excerpt": "Moving identity to system prompt restored cache hits.",
            "score": 0.91,
            "term_coverage": {"matched": 2, "total": 2},
            "matched_terms": ["prompt", "caching"],
            "missing_terms": [],
            "sources": ["semantic"],
            "reasons": ["high cosine"]
        }],
        "semanticChunks": [],
        "contentChunks": [],
        "dateMatches": []
    });

    let recall = render::recall_markdown(&presentation).expect("non-empty recall renders");

    assert!(recall.starts_with("## Recalled notes\n"));
    assert!(recall.contains("**Athanor** (project): The local memory and continuity host."));
    assert!(recall.contains("**Prompt caching breakthrough** (memory #88, memory/2026-12-18.md, Caching): Moving identity to system prompt restored cache hits."));

    for forbidden in [
        "matched_terms",
        "missing_terms",
        "term_coverage",
        "0.91",
        "contentChunks",
        "semanticChunks",
        "<athanor-memories>",
        "</athanor-memories>",
    ] {
        assert!(!recall.contains(forbidden), "recall leaked {forbidden:?}");
    }

    // Empty recall, abstained Orihon, and quiet hallways all produce None.
    assert!(render::recall_markdown(&json!({"found": false})).is_none());
    assert!(
        render::orihon_markdown(&json!({
            "found": true,
            "selection": {"status": "abstained"},
            "pages": [],
            "candidates": [{"turnNo": 3, "text": "irrelevant"}]
        }))
        .is_none()
    );
    assert!(
        render::hallway_bell_markdown(
            &json!({"ok": true, "hallways": [{"hallway": "guild-hall", "unread": 0, "mentions": 0}]}),
            "kodo"
        )
        .is_none()
    );

    // Content-hash dedup suppresses identical turn messages and emits on change.
    let first = render::turn_message(&[Some(&recall)], None).expect("first emission");
    assert_eq!(first.custom_type, "athanor-turn-context");
    assert_eq!(first.hash.len(), 64);
    assert!(render::turn_message(&[Some(&recall)], Some(&first.hash)).is_none());
    assert!(render::turn_message(&[None, Some("   ")], None).is_none());

    let bell = render::hallway_bell_markdown(
        &json!({"ok": true, "hallways": [{"hallway": "guild-hall", "unread": 2, "mentions": 1}]}),
        "kodo",
    )
    .expect("unread hallway renders");
    assert!(bell.contains("## Hallway"));
    assert!(bell.contains("- guild-hall: 2 unread; 1 mention pending for kodo"));
    assert!(!bell.contains("<athanor-attention>"));

    let second = render::turn_message(&[Some(&recall), Some(&bell)], Some(&first.hash))
        .expect("changed content emits");
    assert_ne!(second.hash, first.hash);
}

#[tokio::test]
async fn saved_turns_never_accumulates_multiple_presence_walls_across_many_turns() {
    let fixture = Fixture::new();
    let mut visible = Vec::new();

    for index in 1..=6 {
        let turn_id = format!("turn-{index}");
        visible.push(turn_id.clone());
        let mut request = fixture.request(&turn_id).await;
        request["visibleTurnIds"] = json!(visible);
        let prepared = prepare_inner(&fixture.state, &fixture.meta, request)
            .await
            .unwrap();
        let presence_count = prepared["turns"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|turn| turn["blocks"].as_array().unwrap())
            .filter(|block| block["kind"] == "presence-context")
            .count();

        assert_eq!(
            presence_count, 1,
            "turn {index} must keep only one active presence-context block, not accumulate {index}"
        );
    }

    // Legacy on-disk cache files carrying retiredDynamicThrough are physically compacted on load.
    let legacy_path = cache::file(&fixture.state, &fixture.meta.sender_session);
    crate::store::atomic_json_write(
        &legacy_path,
        &json!({
            "version": 2,
            "turns": [
                {
                    "turnId": "turn-1",
                    "blocks": [
                        {"kind": "room-context", "content": "Room: test-room", "details": null, "timestamp": 1},
                        {"kind": "recall-context", "content": "stale recall", "details": null, "timestamp": 1},
                        {"kind": "presence-context", "content": "stale presence", "details": null, "timestamp": 1}
                    ]
                }
            ],
            "retiredDynamicThrough": {"turn-1": {"recall": 3, "presence": 3}}
        }),
    )
    .unwrap();
    let normalized = cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();

    assert!(normalized.retired_dynamic_through.is_empty());
    assert_eq!(normalized.turns[0].blocks.len(), 1);
    assert_eq!(normalized.turns[0].blocks[0].kind, BlockKind::RoomContext);
}

#[test]
fn coding_and_design_ttsr_triggers_are_suppressed_in_conversation_and_quiet_modes() {
    use protocol::RecallResolvedMode::{Conversation, Mixed, Quiet, Work};

    fn trigger_row(id: i64, family: &str, tags: &[&str]) -> akasha::LessonRecord {
        akasha::LessonRecord {
            id,
            family: family.into(),
            kind_path: format!("{family}/general"),
            scope: "house".into(),
            project: None,
            voice: None,
            register: Vec::new(),
            shape: None,
            stage: Vec::new(),
            title: format!("Guard {id}"),
            lesson: format!("Body {id}"),
            trigger_context: None,
            proof_pattern: None,
            example_text: None,
            example_command: None,
            writers: Vec::new(),
            tools: Vec::new(),
            negation_of: None,
            language_keys: Vec::new(),
            technology_keys: Vec::new(),
            thread_keys: Vec::new(),
            tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
            always_on: false,
            condition: vec!["reject".into()],
            ast_condition: Vec::new(),
            trigger_scope: vec!["text".into()],
            interrupt_mode: Some("block".into()),
            repeat_cooldown_secs: None,
        }
    }

    let request = lessons::LessonPlanRequest {
        turn_id: "turn-1".into(),
        active_project: None,
        manager_available: true,
        deadline: now_ms() + CONTEXT_BUDGET_MS,
        native_user: true,
        capabilities: Capabilities {
            automatic_recall: true,
            top_level: true,
        },
    };
    let rows = vec![
        trigger_row(1, "coding", &["ttsr-approved"]),
        trigger_row(
            2,
            "coding",
            &[
                "ttsr-approved",
                "recall-mode:conversation",
                "recall-mode:quiet",
            ],
        ),
        trigger_row(3, "design", &["ttsr-approved"]),
        trigger_row(4, "project", &["ttsr-approved"]),
        trigger_row(5, "writing", &["ttsr-approved"]),
        trigger_row(6, "writing", &["ttsr-approved", "recall-mode:conversation"]),
    ];
    let plan = lessons::LessonPlan::new(request, rows, Conversation, false);
    let paths = |rules: &Value| -> Vec<String> {
        rules
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|entry| entry["rule"]["path"].as_str().map(str::to_owned))
            .collect()
    };

    // Conversation admits ONLY the explicitly conversation-tagged writing guard.
    assert_eq!(
        paths(&plan.response()["rules"]),
        vec!["athanor://lessons/writing/6"]
    );
    // Quiet admits zero guards, even a mislabeled coding trigger.
    assert_eq!(
        paths(&plan.corrected_rules(Quiet).unwrap()),
        Vec::<String>::new()
    );
    // Work admits untagged coding, design, project, and writing guards.
    let work_admitted = paths(&plan.corrected_rules(Work).unwrap());
    assert!(work_admitted.contains(&"athanor://lessons/coding/1".to_owned()));
    assert!(work_admitted.contains(&"athanor://lessons/design/3".to_owned()));
    assert!(work_admitted.contains(&"athanor://lessons/project/4".to_owned()));
    assert!(work_admitted.contains(&"athanor://lessons/writing/5".to_owned()));
    assert!(!work_admitted.contains(&"athanor://lessons/writing/6".to_owned()));

    // Mixed admits writing guards and tool-scoped engineering guards, while disarming
    // prose-interrupting text-only engineering guards.
    let mixed_admitted = paths(&plan.corrected_rules(Mixed).unwrap());
    assert!(mixed_admitted.contains(&"athanor://lessons/writing/5".to_owned()));
    assert!(!mixed_admitted.contains(&"athanor://lessons/writing/6".to_owned()));
    assert!(!mixed_admitted.contains(&"athanor://lessons/coding/1".to_owned()));
}

#[test]
fn paper_boat_and_anamnesis_wake_render_without_xml_tags_even_when_clipped() {
    let boat = render::paper_boat_markdown(&json!({
        "found": true,
        "id": "4471",
        "title": "Night watch",
        "source_path": "db-only/paper-boats/night.md",
        "body": "Keep the table warm.",
        "unboated": [{"id": 4472, "title": "After midnight"}]
    }))
    .expect("boat renders");
    assert!(boat.starts_with("## Paper boat\n"));
    assert!(boat.contains("Keep the table warm."));
    assert!(boat.contains("[4472] After midnight"));
    assert!(!boat.contains("<athanor-memories>"));
    assert!(!boat.contains("</athanor-memories>"));

    let legacy_fallback = render::paper_boat_markdown(&json!({
        "found": true,
        "wake_context": "<athanor-memories>\nCarry the thread.\n</athanor-memories>"
    }))
    .expect("legacy fallback strips XML wrappers");
    assert!(legacy_fallback.contains("Carry the thread."));
    assert!(!legacy_fallback.contains("<athanor-memories>"));
    assert!(!legacy_fallback.contains("</athanor-memories>"));

    let big_anamnesis = render::anamnesis_markdown(&json!({
        "ok": true,
        "entries": [{
            "kind": "cycle",
            "title": "Long cycle",
            "active": true,
            "counsel": "x".repeat(9_000)
        }]
    }));
    assert!(big_anamnesis.starts_with("## Anamnesis counsel\n"));
    assert!(big_anamnesis.ends_with("...[anamnesis context clipped]"));
    assert!(!big_anamnesis.contains("<athanor-memories>"));
    assert!(!big_anamnesis.contains("</athanor-memories>"));
}

#[test]
fn amended_by_from_real_protocol_struct_renders_in_turn_message() {
    let primary = serde_json::to_value(protocol::RecallAmendedBy {
        memory_id: 4600,
        changed: "Token rotation window changed to 24h.".into(),
    })
    .unwrap();
    let bare = serde_json::to_value(protocol::RecallAmendedBy {
        memory_id: 4601,
        changed: String::new(),
    })
    .unwrap();
    let legacy = json!({"memory_id": 4602, "note": "Legacy snake_case note."});
    let presentation = json!({
        "found": true,
        "canonMatches": [],
        "retrievalCandidates": [{
            "memory_id": 4500,
            "title": "Token rotation policy",
            "source_path": "memory/2026-12-10.md",
            "excerpt": "Tokens rotate every 7 days.",
            "amendedBy": [primary, bare, legacy]
        }],
        "dateMatches": []
    });

    let recall = render::recall_markdown(&presentation).expect("recalled candidate renders");
    let turn = render::turn_message(&[Some(&recall)], None).expect("turn_message renders");

    assert!(
        turn.text
            .contains("amended by #4600: Token rotation window changed to 24h."),
        "camelCase RecallAmendedBy missing from turn_message: {}",
        turn.text
    );
    assert!(
        turn.text.contains("amended by #4601"),
        "bare camelCase RecallAmendedBy missing from turn_message: {}",
        turn.text
    );
    assert!(
        turn.text.contains("amended by #4602: Legacy snake_case note."),
        "legacy amendment fallback missing from turn_message: {}",
        turn.text
    );
}

#[tokio::test]
async fn deliver_turn_message_false_preserves_dedup_hash_until_delivery() {
    let fixture = Fixture::new();

    // Turn 1: adapter cannot deliver turn_message; Host must NOT advance last_turn_hash.
    let mut t1 = fixture.request("t1").await;
    t1["prompt"] = json!("Please ultrathink the routing contract.");
    t1["deliverTurnMessage"] = json!(false);
    let r1 = prepare_inner(&fixture.state, &fixture.meta, t1)
        .await
        .unwrap();
    let first_hash = text(&r1["turn_message"]["hash"]).to_owned();
    assert!(!first_hash.is_empty(), "assembled turn_message carries hash");
    let saved1 = cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();
    assert!(
        saved1.last_turn_hash.is_none(),
        "deliverTurnMessage=false must not advance saved.last_turn_hash"
    );

    // Turn 2: omitted deliverTurnMessage defaults to true; identical content MUST still emit.
    let mut t2 = fixture.request("t2").await;
    t2["visibleTurnIds"] = json!(["t1", "t2"]);
    t2["prompt"] = json!("Please ultrathink the routing contract.");
    let r2 = prepare_inner(&fixture.state, &fixture.meta, t2)
        .await
        .unwrap();
    assert_eq!(
        text(&r2["turn_message"]["hash"]),
        first_hash,
        "next deliverable turn must not be falsely deduplicated"
    );
    let saved2 = cache::load(&fixture.state, &fixture.meta.sender_session, None, &[]).unwrap();
    assert_eq!(saved2.last_turn_hash.as_deref(), Some(first_hash.as_str()));

    // Turn 3: now that Turn 2 delivered it, identical content IS deduplicated.
    let mut t3 = fixture.request("t3").await;
    t3["visibleTurnIds"] = json!(["t1", "t2", "t3"]);
    t3["prompt"] = json!("Please ultrathink the routing contract.");
    t3["deliverTurnMessage"] = json!(true);
    let r3 = prepare_inner(&fixture.state, &fixture.meta, t3)
        .await
        .unwrap();
    assert!(
        r3["turn_message"].is_null(),
        "identical content after delivered turn must deduplicate: {r3}"
    );
}

#[tokio::test]
async fn pulse_rotation_uses_plain_room_summary_without_xml_or_boilerplate() {
    let fixture = Fixture::new();
    let pulse_path = fixture.state.config.room_dir.join("presence-pulse.md");
    std::fs::write(&pulse_path, "Initial pulse.\n").unwrap();

    prepare_inner(&fixture.state, &fixture.meta, fixture.request("t1").await)
        .await
        .unwrap();

    std::fs::write(&pulse_path, "Rotated pulse.\n").unwrap();
    let mut t2 = fixture.request("t2").await;
    t2["visibleTurnIds"] = json!(["t1", "t2"]);
    let rotated = prepare_inner(&fixture.state, &fixture.meta, t2)
        .await
        .unwrap();

    assert_eq!(rotated["invalidationReason"], "presence-pulse-changed");

    let runtime = fixture.state.runtime.lock().await;
    let (frame, _) = runtime
        .presence
        .session_state(&fixture.meta.sender_session)
        .expect("rotated Presence frame exists");
    let identity_material = frame
        .identity
        .iter()
        .find(|material| material.id == "identity:active-spirit")
        .expect("rotated frame retains identity:active-spirit");

    assert_eq!(
        identity_material.body,
        "Room: test-room\nSpirit: Test\nOperator: Operator"
    );

    for surface in [
        identity_material.body.as_str(),
        frame.rendered.as_str(),
        text(&rotated["system_prompt_appendix"]["text"]),
    ] {
        for forbidden in [
            "<athanor-memories>",
            "</athanor-memories>",
            "hidden LLM context only",
        ] {
            assert!(
                !surface.contains(forbidden),
                "rotated Presence leaked {forbidden:?} into surface:\n{surface}"
            );
        }
    }
}

#[tokio::test]
async fn invalidate_clears_wake_snapshot_and_rearms_wake_on_next_prepare() {
    let fixture = Fixture::new();
    let mut first_req = fixture.request("t1").await;
    first_req["freshConversation"] = json!(false);
    prepare_inner(&fixture.state, &fixture.meta, first_req)
        .await
        .unwrap();

    // Seed a woken session carrying a session-start boat in wake_snapshot.
    let mut ctx = session(&fixture.state, &fixture.meta.sender_session).await;
    let saved = ctx.saved.as_mut().expect("saved session exists");
    saved.woken = true;
    saved.wake_snapshot = Some(cache::WakeSnapshot {
        paper_boat: Some("## Paper boat\nStale session-start boat.".into()),
        quest_board: None,
        anamnesis_wake: None,
    });
    saved.system_prompt_appendix = None;
    cache::commit(&fixture.state, &fixture.meta.sender_session, saved).unwrap();
    ctx.woken = true;
    drop(ctx);

    let mut before_req = fixture.request("t2").await;
    before_req["visibleTurnIds"] = json!(["t1", "t2"]);
    let before = prepare_inner(&fixture.state, &fixture.meta, before_req)
        .await
        .unwrap();
    assert!(
        text(&before["system_prompt_appendix"]["text"]).contains("Stale session-start boat."),
        "pre-compaction appendix embeds initial boat"
    );

    // Compaction / handoff calls invalidate: clears wake_snapshot, woken, and rearms wake.
    let mut ctx = session(&fixture.state, &fixture.meta.sender_session).await;
    invalidate(&fixture.state, &fixture.meta.sender_session, &mut ctx).unwrap();
    assert!(!ctx.woken, "in-memory context.woken must reset");
    let saved_after = ctx.saved.as_ref().unwrap();
    assert!(saved_after.wake_snapshot.is_none());
    assert!(!saved_after.woken);
    assert!(saved_after.wake_refresh_pending);
    drop(ctx);

    let mut after_req = fixture.request("t3").await;
    after_req["visibleTurnIds"] = json!(["t1", "t2", "t3"]);
    after_req["freshConversation"] = json!(false);
    let after = prepare_inner(&fixture.state, &fixture.meta, after_req)
        .await
        .unwrap();
    let after_text = text(&after["system_prompt_appendix"]["text"]);

    assert!(
        !after_text.contains("Stale session-start boat."),
        "post-invalidate appendix must not retain stale boat: {after_text}"
    );
    assert!(
        after["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| warning == "paper boat unavailable"),
        "post-invalidate prepare must attempt a fresh PaperBoatWake even when freshConversation=false: {after}"
    );
}

#[test]
fn paper_boat_markdown_uses_protocol_wake_context_with_orientation() {
    let from_body = render::paper_boat_markdown(&json!({
        "found": true,
        "id": "4471",
        "title": "Night watch",
        "source_path": "db-only/paper-boats/night.md",
        "body": "Keep the table warm.",
        "unboated": [{"id": 4472, "title": "After midnight"}]
    }))
    .expect("renders via protocol::format_paper_boat_wake_context");
    assert!(from_body.starts_with("## Paper boat\n"));
    assert!(from_body.contains("Lived continuity from the room's previous waking self"));
    assert!(from_body.contains("Note: 1 memory was written after this boat."));
    assert!(!from_body.contains("STALE BOAT"));
    assert!(from_body.contains("[4472] After midnight"));
    assert!(from_body.contains("Keep the table warm."));

    let protocol_result = protocol::PaperBoatWakeResult {
        ok: true,
        found: true,
        room: "test-room".into(),
        id: Some("4473".into()),
        title: Some("Handoff boat".into()),
        body: Some("Carry the lantern.".into()),
        date: Some("2026-12-19".into()),
        source_path: Some("db-only/paper-boats/handoff.md".into()),
        created_at: Some("2026-12-19T12:00:00Z".into()),
        author: Some(summoning::PaperBoatAuthor::Operator {
            name: "Solarisael".into(),
        }),
        unboated: Vec::new(),
        unboated_truncated: false,
        warnings: Vec::new(),
        wake_context: Some(protocol::format_paper_boat_wake_context(
            "Handoff boat",
            "db-only/paper-boats/handoff.md",
            "Carry the lantern.",
            Some(&summoning::PaperBoatAuthor::Operator {
                name: "Solarisael".into(),
            }),
            &[],
        )),
    };
    let rendered = render::paper_boat_markdown(&serde_json::to_value(&protocol_result).unwrap())
        .expect("renders protocol wake_context");
    assert_eq!(rendered, protocol_result.wake_context.unwrap());
    assert!(rendered.contains("Operator-authored handoff from Solarisael."));
    assert!(!rendered.contains("<athanor-memories>"));
}

#[tokio::test]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL; creates and drops one isolated schema"]
async fn fresh_prepare_populates_wake_sections_and_invalidate_refreshes_paper_boat() {
    use futures_util::FutureExt;

    let url = std::env::var("ATHANOR_SUBSTRATE_TEST_DATABASE_URL")
        .expect("wake appendix integration proof requires a dedicated PostgreSQL URL");
    let lower = url.to_ascii_lowercase();
    assert!(
        !lower.contains("solarisael_memory") && !lower.contains("solarisael-house"),
        "refusing a live or production-looking database"
    );

    let options: sqlx::postgres::PgConnectOptions = url.parse().expect("valid test database URL");
    let admin = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(options.clone())
        .await
        .expect("isolated database reachable");
    let schema = format!("athanor_wake_appendix_{}", uuid::Uuid::new_v4().simple());
    let house_id = format!("test-house-{}", uuid::Uuid::new_v4().simple());
    sqlx::query(&format!("CREATE SCHEMA {schema}"))
        .execute(&admin)
        .await
        .expect("isolated schema creates");

    let connection_schema = schema.clone();
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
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
        .await
        .expect("scoped pool connects");

    let house_for_cleanup = house_id.clone();
    let observation = std::panic::AssertUnwindSafe(async {
        akasha::migrations::run_migrations(&pool)
            .await
            .expect("canonical migrations apply");

        let cfg = akasha::Config {
            database_url: url.clone(),
            embed_url: None,
            embed_model: "disabled".into(),
            embed_dimension: 2048,
            embedding_mode: akasha::EmbeddingMode::DisabledForTest,
            giga_source_ledger_dir: None,
            giga_source_room: None,
            house_tz: "America/Sao_Paulo".into(),
            nats_url: None,
        };

        // 1. Seed initial Paper Boat #1, offered Quest, and wake Anamnesis pillar.
        akasha::paper_boat_sleep(
            &pool,
            &cfg,
            summoning::PaperBoatSleepRequest::new(
                "test-room".into(),
                "Initial session-start boat: lantern lit on desk.".into(),
                false,
            )
            .unwrap(),
        )
        .await
        .unwrap();

        let digest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        sqlx::query(
            "INSERT INTO docket.quests (
                house_id, kind, title, body, authority_ceiling,
                posted_by_room, posted_by_spirit,
                intent_authority_principal, acceptance_policy,
                acceptance_policy_digest, review_class, importance, state, activated_at
             )
             VALUES (
                $1, 'maintenance', 'Inspect lantern wick', 'Check the lamp before nightfall.', 'operator',
                'test-room', 'Test',
                'test-authority', '{\"criteria\":[\"wick trimmed\"]}'::jsonb,
                $2, 'R1', 'hint', 'offered', NOW()
             )",
        )
        .bind(&house_id)
        .bind(digest)
        .execute(&pool)
        .await
        .unwrap();

        let room = hearth::RoomKey::new("test-room").unwrap();
        let pillar = summoning::AnamnesisAddRequest::new(
            room,
            summoning::AnamnesisKind::Pillar,
            summoning::AnamnesisFidelity::Record,
            summoning::AnamnesisActivation::Wake,
            "Steady hand at midnight".into(),
            summoning::AnamnesisAddDetails {
                shape: Some("cadence".into()),
                dormant: false,
                ramp: "Late fatigue tempts rushed shortcuts.".into(),
                counsel: Some("Measure before cutting, even when tired.".into()),
                peak: None,
                beginning: None,
                verify_note: None,
                canon: vec![],
                source_paths: vec![],
                tags: vec!["wake".into()],
                allow_empty_cycle: false,
                seed_rep: None,
            },
        )
        .unwrap();
        akasha::anamnesis_write(&pool, &cfg, summoning::AnamnesisWriteRequest::Add(pillar))
            .await
            .unwrap();

        let fixture = Fixture::with_substrate_config(
            Some(pool.clone()),
            Some(url.clone()),
            house_id.clone(),
            None,
        );

        // Fresh session prepare_inner must populate paper_boat, quest_board, and anamnesis_wake.
        let mut req1 = fixture.request("t1").await;
        req1["freshConversation"] = json!(true);
        let first = prepare_inner(&fixture.state, &fixture.meta, req1)
            .await
            .unwrap();
        let first_text = text(&first["system_prompt_appendix"]["text"]);
        let first_hash = text(&first["system_prompt_appendix"]["hash"]).to_owned();

        assert!(first_text.contains("## Paper boat"), "{first_text}");
        assert!(
            first_text.contains("Receive it as lived continuity"),
            "{first_text}"
        );
        assert!(
            first_text.contains("Initial session-start boat: lantern lit on desk."),
            "{first_text}"
        );
        assert!(first_text.contains("## Quest board"), "{first_text}");
        assert!(first_text.contains("Inspect lantern wick"), "{first_text}");
        assert!(first_text.contains("## Anamnesis counsel"), "{first_text}");
        assert!(first_text.contains("Steady hand at midnight"), "{first_text}");
        assert!(
            first_text.contains("Measure before cutting, even when tired."),
            "{first_text}"
        );
        assert!(!first_text.contains("<athanor-memories>"), "{first_text}");

        // 2. Cast new Paper Boat #2 (/handoff), invalidate, and prepare next fresh turn.
        akasha::paper_boat_sleep(
            &pool,
            &cfg,
            summoning::PaperBoatSleepRequest::new(
                "test-room".into(),
                "Handoff boat #2: harbor gate secured for morning watch.".into(),
                false,
            )
            .unwrap(),
        )
        .await
        .unwrap();

        let mut ctx = session(&fixture.state, &fixture.meta.sender_session).await;
        invalidate(&fixture.state, &fixture.meta.sender_session, &mut ctx).unwrap();
        drop(ctx);

        let mut req2 = fixture.request("t2").await;
        req2["visibleTurnIds"] = json!(["t2"]);
        req2["freshConversation"] = json!(true);
        let second = prepare_inner(&fixture.state, &fixture.meta, req2)
            .await
            .unwrap();
        let second_text = text(&second["system_prompt_appendix"]["text"]);
        let second_hash = text(&second["system_prompt_appendix"]["hash"]).to_owned();

        assert_ne!(second_hash, first_hash);
        assert!(
            second_text.contains("Handoff boat #2: harbor gate secured for morning watch."),
            "post-handoff appendix must embed new boat: {second_text}"
        );
        assert!(
            !second_text.contains("Initial session-start boat: lantern lit on desk."),
            "post-handoff appendix must drop stale session-start boat: {second_text}"
        );
        assert!(second_text.contains("Inspect lantern wick"), "{second_text}");
        assert!(second_text.contains("Steady hand at midnight"), "{second_text}");

        // 3. Cast Paper Boat #3, invalidate, and verify non-fresh compaction also refreshes the boat.
        akasha::paper_boat_sleep(
            &pool,
            &cfg,
            summoning::PaperBoatSleepRequest::new(
                "test-room".into(),
                "Post-compaction boat #3: carried across retained turns.".into(),
                false,
            )
            .unwrap(),
        )
        .await
        .unwrap();

        let mut ctx = session(&fixture.state, &fixture.meta.sender_session).await;
        invalidate(&fixture.state, &fixture.meta.sender_session, &mut ctx).unwrap();
        drop(ctx);

        let mut req3 = fixture.request("t3").await;
        req3["visibleTurnIds"] = json!(["t2", "t3"]);
        req3["freshConversation"] = json!(false);
        let third = prepare_inner(&fixture.state, &fixture.meta, req3)
            .await
            .unwrap();
        let third_text = text(&third["system_prompt_appendix"]["text"]);

        assert!(
            third_text.contains("Post-compaction boat #3: carried across retained turns."),
            "non-fresh compaction appendix must also refresh boat: {third_text}"
        );
        assert!(
            !third_text.contains("Handoff boat #2"),
            "previous boat must be replaced: {third_text}"
        );
    })
    .catch_unwind()
    .await;

    let _ = sqlx::query("DELETE FROM docket.quests WHERE house_id = $1")
        .bind(&house_for_cleanup)
        .execute(&pool)
        .await;
    pool.close().await;
    sqlx::query(&format!("DROP SCHEMA IF EXISTS {schema} CASCADE"))
        .execute(&admin)
        .await
        .expect("isolated wake appendix schema drops");
    admin.close().await;

    if let Err(panic) = observation {
        std::panic::resume_unwind(panic);
    }
}

#[tokio::test]
async fn invalidate_marks_wake_refresh_pending_even_before_initial_wake_succeeds() {
    let fixture = Fixture::new();
    let saved = SavedSession::default();
    cache::commit(&fixture.state, &fixture.meta.sender_session, &saved).unwrap();

    let mut ctx = session(&fixture.state, &fixture.meta.sender_session).await;
    invalidate(&fixture.state, &fixture.meta.sender_session, &mut ctx).unwrap();

    let refreshed = ctx.saved.as_ref().expect("saved session kept after invalidate");
    assert!(refreshed.wake_refresh_pending);
    assert!(!refreshed.woken);
    assert!(refreshed.wake_snapshot.is_none());
}
