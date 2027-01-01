use hearth::machines::{
    docket::AcceptanceVerdict,
    giga::GigaReviewEvent,
    hallway_knock::KnockEvent,
    orihon::OrihonMode,
    restart::RestartEvent,
    spells::{CastPhase, ModelHonesty},
    spirits::SpiritEvent,
    worker_lifecycle::InstanceEvent,
};
use hearth_ids::{
    CalendarDate, CommonsOrRoomKey, Elevation, NonEmptyText, OperatorKey, PositiveId, RoomKey,
    Sha256Hex, Slug, UuidLower, VisibilityScope,
};
use protocol::{
    ClientCommand, ClientEnvelope, CommandMeta, EventMeta, Failure, FailureClass, PROTOCOL_VERSION,
    commands::{
        commons::TriggerScope,
        hallway::{HallwayKnockCreate, HallwayKnockStep, HallwayPost},
        memory::{AmendMemory, CanonWrite, LessonRequest, LessonWrite, RecallQuery, RememberWrite},
        planes::{DocketAction, GigaReviewCommand, RestartAction},
        runtime::{ChatSay, OrihonModeSet, SpellCastRecord, SpiritStep, WorkerStep},
    },
    redact_secrets,
};
use std::num::{NonZeroU16, NonZeroU32};

fn sample_meta() -> CommandMeta {
    CommandMeta {
        request_id: UuidLower::parse("550e8400-e29b-41d4-a716-446655440000").unwrap(),
        room: RoomKey::parse("kintsu").unwrap(),
        operator: Some(OperatorKey::parse("sol").unwrap()),
        correlation_id: None,
        expires_at: None,
        max_hops: 4,
    }
}

#[test]
fn client_command_samples_round_trip_through_serde_json() {
    let uid = UuidLower::parse("550e8400-e29b-41d4-a716-446655440001").unwrap();
    let sha = Sha256Hex::parse("a".repeat(64)).unwrap();
    let slug = Slug::parse("clean-core").unwrap();
    let id1 = PositiveId::parse(1).unwrap();

    let all: Vec<ClientCommand> = vec![
        ClientCommand::RecallQuery(RecallQuery {
            include_neighbors: true,
            query: NonEmptyText::parse("athanor architecture").unwrap(),
            limit: NonZeroU16::new(8),
        }),
        ClientCommand::RememberWrite(RememberWrite::Memory {
            room: Some(CommonsOrRoomKey::Commons),
            title: NonEmptyText::parse("Milestone 1").unwrap(),
            body: NonEmptyText::parse("Pure core landed").unwrap(),
            scope: VisibilityScope::Up {
                min_elevation: Elevation::parse(2).unwrap(),
            },
            event_date: Some(CalendarDate::parse("2026-12-25").unwrap()),
            supersedes: Some(id1),
        }),
        ClientCommand::RememberWrite(RememberWrite::Lesson(LessonRequest {
            room: Some(CommonsOrRoomKey::Commons),
            rule: Some(NonEmptyText::parse("Keep one owner").unwrap()),
            supersedes: Some(id1),
            lesson: LessonWrite::Coding {
                slug: slug.clone(),
                title: NonEmptyText::parse("T").unwrap(),
                body: NonEmptyText::parse("B").unwrap(),
                tags: vec!["familiar-role:shared".to_owned().try_into().unwrap()],
            },
        })),
        ClientCommand::RememberWrite(RememberWrite::Lesson(LessonRequest {
            room: Some(CommonsOrRoomKey::Commons),
            rule: None,
            supersedes: None,
            lesson: LessonWrite::Project {
                project: Slug::parse("the-athanor").unwrap(),
                slug: slug.clone(),
                title: NonEmptyText::parse("T").unwrap(),
                body: NonEmptyText::parse("B").unwrap(),
                tags: vec!["specialty-3d".to_owned().try_into().unwrap()],
            },
        })),
        ClientCommand::RememberWrite(RememberWrite::Lesson(LessonRequest {
            room: None,
            rule: None,
            supersedes: None,
            lesson: LessonWrite::Writing {
                slug: slug.clone(),
                title: NonEmptyText::parse("T").unwrap(),
                body: NonEmptyText::parse("B").unwrap(),
                tags: Vec::new(),
            },
        })),
        ClientCommand::RememberWrite(RememberWrite::Lesson(LessonRequest {
            room: None,
            rule: None,
            supersedes: None,
            lesson: LessonWrite::Design {
                slug: slug.clone(),
                title: NonEmptyText::parse("T").unwrap(),
                body: NonEmptyText::parse("B").unwrap(),
                tags: Vec::new(),
            },
        })),
        ClientCommand::RememberWrite(RememberWrite::Lesson(LessonRequest {
            room: None,
            rule: None,
            supersedes: None,
            lesson: LessonWrite::Audio {
                slug: slug.clone(),
                stage: Slug::parse("mix").unwrap(),
                title: NonEmptyText::parse("T").unwrap(),
                body: NonEmptyText::parse("B").unwrap(),
                tags: Vec::new(),
            },
        })),
        ClientCommand::AmendMemory(AmendMemory {
            target_id: id1,
            changed: NonEmptyText::parse("updated detail").unwrap(),
        }),
        ClientCommand::CanonWrite(CanonWrite {
            owner: CommonsOrRoomKey::Commons,
            name: NonEmptyText::parse("The Athanor").unwrap(),
            entity_type: Slug::parse("project").unwrap(),
            summary: NonEmptyText::parse("Sovereign continuity").unwrap(),
            scope: VisibilityScope::Company {},
            supersedes: None,
        }),
        ClientCommand::HallwayPost(HallwayPost {
            reply_to: None,
            hallway: Slug::parse("family-hallway").unwrap(),
            body: NonEmptyText::parse("hello").unwrap(),
            thread: None,
        }),
        ClientCommand::HallwayKnockCreate(HallwayKnockCreate {
            message_sequence: None,
            target_room: RoomKey::parse("kodo").unwrap(),
            prompt: NonEmptyText::parse("wake up").unwrap(),
            ttl_secs: NonZeroU32::new(60).unwrap(),
        }),
        ClientCommand::HallwayKnockStep(HallwayKnockStep {
            knock_id: uid,
            event: KnockEvent::Claim,
        }),
        ClientCommand::Docket(DocketAction::PostQuest {
            goal_id: id1,
            slug: slug.clone(),
            title: NonEmptyText::parse("Q").unwrap(),
        }),
        ClientCommand::Docket(DocketAction::Claim { quest_id: id1 }),
        ClientCommand::Docket(DocketAction::Submit {
            quest_id: id1,
            attempt_id: id1,
            summary: NonEmptyText::parse("done").unwrap(),
        }),
        ClientCommand::Docket(DocketAction::SettleItem {
            quest_id: id1,
            item_id: id1,
            verdict: AcceptanceVerdict::Met,
        }),
        ClientCommand::Docket(DocketAction::Abandon {
            quest_id: id1,
            reason: NonEmptyText::parse("superseded").unwrap(),
        }),
        ClientCommand::Restart(RestartAction::Request {
            reason: NonEmptyText::parse("upgrade").unwrap(),
            capability_digest: sha.clone(),
        }),
        ClientCommand::Restart(RestartAction::Transition {
            intent_id: uid,
            event: RestartEvent::VerifySuccessor,
            proof_digest: sha.clone(),
        }),
        ClientCommand::GigaReview(GigaReviewCommand {
            candidate_id: id1,
            event: GigaReviewEvent::Promote,
            note: Some(NonEmptyText::parse("looks good").unwrap()),
        }),
        ClientCommand::ChatSay(ChatSay {
            turn_id: uid,
            text: NonEmptyText::parse("shalom").unwrap(),
        }),
        ClientCommand::OrihonModeSet(OrihonModeSet {
            mode: OrihonMode::Fold,
        }),
        ClientCommand::SpellCastRecord(
            SpellCastRecord::new(
                uid,
                Slug::parse("locust-swarm").unwrap(),
                ModelHonesty::Primary,
                CastPhase::Delivered,
                0,
                sha.clone(),
            )
            .unwrap(),
        ),
        ClientCommand::WorkerStep(WorkerStep {
            instance_id: uid,
            event: InstanceEvent::BudgetExhausted,
        }),
        ClientCommand::SpiritStep(SpiritStep {
            target_room: RoomKey::parse("tuner").unwrap(),
            event: SpiritEvent::Retire,
        }),
    ];

    for cmd in all {
        let env = ClientEnvelope {
            version: PROTOCOL_VERSION,
            meta: sample_meta(),
            command: cmd,
        };
        let wire = serde_json::to_string(&env).unwrap();
        let back: ClientEnvelope = serde_json::from_str(&wire).unwrap();
        assert_eq!(back, env);
    }

    let em = EventMeta {
        projection_id: Slug::parse("recall-policy").unwrap(),
        sequence: 7,
        state_hash: sha,
    };
    assert_eq!(
        serde_json::from_str::<EventMeta>(&serde_json::to_string(&em).unwrap()).unwrap(),
        em
    );
}

#[test]
fn unknown_fields_and_illegal_wire_states_are_rejected() {
    // Cross-command contamination
    let contaminated = r#"{
        "meta": {"request_id": "550e8400-e29b-41d4-a716-446655440000", "room": "kintsu"},
        "command": {"type": "recall_query", "query": "hi", "knock_id": "550e8400-e29b-41d4-a716-446655440001"}
    }"#;
    assert!(serde_json::from_str::<ClientEnvelope>(contaminated).is_err());

    // SilentFallback + Delivered rejected at the wire edge
    let bad_spell = format!(
        r#"{{
            "meta": {{"request_id": "550e8400-e29b-41d4-a716-446655440000", "room": "kintsu"}},
            "command": {{
                "type": "spell_cast_record",
                "cast_id": "550e8400-e29b-41d4-a716-446655440001",
                "spell_id": "locust-swarm",
                "honesty": "silent_fallback",
                "phase": "delivered",
                "bounces": 0,
                "target_digest": "{}"
            }}
        }}"#,
        "b".repeat(64)
    );
    assert!(serde_json::from_str::<ClientEnvelope>(&bad_spell).is_err());

    // Zero ttl_secs and zero limit rejected
    let zero_ttl = r#"{
        "meta": {"request_id": "550e8400-e29b-41d4-a716-446655440000", "room": "kintsu"},
        "command": {"type": "hallway_knock_create", "target_room": "kodo", "prompt": "hi", "ttl_secs": 0}
    }"#;
    assert!(serde_json::from_str::<ClientEnvelope>(zero_ttl).is_err());
    let zero_limit = r#"{
        "meta": {"request_id": "550e8400-e29b-41d4-a716-446655440000", "room": "kintsu"},
        "command": {"type": "recall_query", "query": "hi", "limit": 0}
    }"#;
    assert!(serde_json::from_str::<ClientEnvelope>(zero_limit).is_err());
    assert!(
        SpellCastRecord::new(
            UuidLower::parse("550e8400-e29b-41d4-a716-446655440001").unwrap(),
            Slug::parse("locust-swarm").unwrap(),
            ModelHonesty::SilentFallback,
            CastPhase::Delivered,
            0,
            Sha256Hex::parse("a".repeat(64)).unwrap(),
        )
        .is_err()
    );
}

#[test]
fn lesson_cards_reject_other_families_fields_and_multiline_rules() {
    use serde_json::json;
    let mut lesson = json!({"type":"remember_write", "kind":"lesson", "family":"coding",
        "slug":"one","title":"One","body":"Detail","rule":"界".repeat(240)});
    assert!(serde_json::from_value::<ClientCommand>(lesson.clone()).is_ok());
    for rule in ["x\ny".to_owned(), "x\u{2028}y".to_owned(), "界".repeat(241)] {
        lesson["rule"] = rule.into();
        assert!(serde_json::from_value::<ClientCommand>(lesson.clone()).is_err());
    }
    lesson["rule"] = "One".into();
    lesson["project"] = "other".into();
    assert!(serde_json::from_value::<ClientCommand>(lesson).is_err());
}

#[test]
fn trigger_tool_names_are_checked_without_trimming() {
    let longest = "a".repeat(64);
    let too_long = "a".repeat(65);
    let cases = [
        ("ast_grep-2", true),
        (longest.as_str(), true),
        (too_long.as_str(), false),
        ("", false),
        ("2edit", false),
        ("edit\n", false),
        ("\u{a0}edit", false),
        ("edit\u{a0}", false),
    ];

    for (name, accepted) in cases {
        for wire in [
            serde_json::json!({"named_tool": name}),
            serde_json::json!({"named_tool_path": {"tool": name, "glob": "src/*.rs"}}),
        ] {
            match serde_json::from_value::<TriggerScope>(wire.clone()) {
                Ok(scope) => {
                    assert!(accepted, "accepted {wire}");
                    assert_eq!(serde_json::to_value(scope).unwrap(), wire);
                }
                Err(error) => assert!(!accepted, "refused {wire}: {error}"),
            }
        }
    }
}

#[test]
fn failure_redacts_wrapped_and_multiline_secrets_and_enforces_retryable() {
    let msg = "line1\n{\"authorization\": \"Bearer secret123\", \"password\": \"jsonpass99\", \"dsn\": \"postgres://u:p@h/db\"}\n(nats://u:p@h) 'sk-99999' password=hunter2 Bearer:abc";
    let call_line = line!() + 1;
    let f = Failure::new(FailureClass::Unavailable, "pg_down", "akasha", msg);
    assert!(f.retryable());
    assert!(f.message().contains('\n'), "newlines must be preserved");
    for leaked in [
        "secret123",
        "jsonpass99",
        "u:p@h",
        "sk-99999",
        "hunter2",
        "abc",
    ] {
        assert!(
            !f.message().contains(leaked),
            "leaked {leaked} in: {}",
            f.message()
        );
    }
    assert_eq!(f.hop().file, file!());
    assert_eq!(f.hop().line, call_line);
    for (raw, must_hide) in [
        ("Authorization: Basic dXNlcjpwYXNz", "dXNlcjpwYXNz"),
        ("Authorization:Bearer secret123", "secret123"),
        ("Authorization:Basic dXNlcjpwYXNz", "dXNlcjpwYXNz"),
        (r#"password="hunter2""#, "hunter2"),
        (r#"token="secret123""#, "secret123"),
        ("api_key='mykey'", "mykey"),
        ("password= hunter2", "hunter2"),
        ("OPENAI_API_KEY=sk-12345", "12345"),
        ("GITHUB_TOKEN=ghp_abc123", "abc123"),
        ("AWS_ACCESS_KEY_ID=AKIA123456", "123456"),
        ("db_password=supersecret", "supersecret"),
        ("x-api-key: topsecret", "topsecret"),
        (r#"{"access_token": "tok_xyz"}"#, "tok_xyz"),
        ("https://api.example.com/v1?api_key=qsecret9", "qsecret9"),
    ] {
        let out = redact_secrets(&format!("start {raw} end"));
        assert!(
            out.starts_with("start ") && out.ends_with(" end"),
            "lost context: {out}"
        );
        assert!(
            !out.contains(must_hide),
            "leaked {must_hide} from `{raw}` -> `{out}`"
        );
    }

    // Failure round-trip through serde_json
    let wire_f = serde_json::to_string(&f).unwrap();
    assert_eq!(serde_json::from_str::<Failure>(&wire_f).unwrap(), f);

    // Deserializing mismatched retryable fails; deserializing raw secret redacts it
    let bad_retry = r#"{"class":"invalid_input","code":"x","message":"ok","retryable":true,"hop":{"layer":"a","file":"b","line":1}}"#;
    assert!(serde_json::from_str::<Failure>(bad_retry).is_err());
    let raw_secret = r#"{"class":"invalid_input","code":"x","message":"Bearer tok999","retryable":false,"hop":{"layer":"a","file":"b","line":1}}"#;
    let parsed: Failure = serde_json::from_str(raw_secret).unwrap();
    assert!(!parsed.message().contains("tok999"));
}

mod server {
    use super::sample_meta;
    use hearth_ids::UuidLower;
    use protocol::{
        ClientCommand, EventMeta, Failure, FailureClass, PROTOCOL_VERSION, PortableControl,
        PortableReply, PortableRequest, RecallHit, ServerBody, ServerEnvelope, ServerEvent,
        ServerResponse,
    };
    use serde::{Serialize, de::DeserializeOwned};
    use std::fmt::Debug;

    const ID: &str = "550e8400-e29b-41d4-a716-446655440001";

    /// Check the public spelling independently of the serializer. Add one foreign
    /// field to the same valid object so another defect cannot explain rejection.
    fn strict<T>(wire: &str) -> serde_json::Result<T>
    where
        T: DeserializeOwned + Serialize + Debug + PartialEq,
    {
        let decoded = serde_json::from_str::<T>(wire)?;
        let encoded = serde_json::to_string(&decoded)?;
        assert_eq!(serde_json::from_str::<T>(&encoded)?, decoded);

        let contaminated = wire.replacen('{', r#"{"foreign":true,"#, 1);
        let err = serde_json::from_str::<T>(&contaminated).unwrap_err();
        assert!(err.to_string().contains("foreign"), "{wire}: {err}");

        Ok(decoded)
    }

    /// An origin names a speaker in prepared text, so nothing vague or forged may pass.
    #[test]
    fn a_turn_origin_names_one_harness_and_session() {
        let record = |origin: &str| {
            let wire = format!(
                r#"{{"type":"research","action":"orihon_record","text":"hi","origin":{origin}}}"#
            );
            serde_json::from_str::<ClientCommand>(&wire)
        };
        assert!(record(r#"{"harness":"claude-code","harness_session_id":"s"}"#).is_ok());
        for origin in [
            r#"{"harness":"omp"}"#,
            r#"{"harness_session_id":"s"}"#,
            r#"{"harness":"OMP] [via","harness_session_id":"s"}"#,
            r#"{"harness":"omp","harness_session_id":"  "}"#,
            r#"{"harness":"omp","harness_session_id":"s","source_turn_id":""}"#,
            r#"{"harness":"omp","harness_session_id":"s","said_at":"yesterday"}"#,
            r#"{"harness":"omp","harness_session_id":"s","recorded_at":"2026-12-26T13:55:00Z"}"#,
        ] {
            assert!(record(origin).is_err(), "{origin}");
        }

        let opening = r#"{"type":"prepare_context","query":"q","max_bytes":1,"opening":{"harness":"omp","harness_session_id":"s","source_turn_id":"s:1"}}"#;
        assert!(serde_json::from_str::<ClientCommand>(opening).is_err());
    }

    #[test]
    fn organ_commands_and_replies_reject_foreign_fields() -> serde_json::Result<()> {
        for (command, response, receipt) in [
            (
                r#"{"type":"commons","action":"hallway_join","hallway":"shore"}"#,
                r#"{"type":"commons","action":"hallway_join","hallway":"shore"}"#,
                Some("hallway_join"),
            ),
            (
                r#"{"type":"continuity","action":"sleep","body":"Tide is turning"}"#,
                r#"{"type":"continuity","action":"sleep","memory_id":9,"outbox_id":3,"source_path":"db-only/boat"}"#,
                Some("sleep"),
            ),
            (
                r#"{"type":"library","action":"familiar_status"}"#,
                r#"{"type":"library","action":"familiar_status","effective":{"version":1,"familiars":[]}}"#,
                None,
            ),
            (
                r#"{"type":"magic","action":"spell_list","scope":"room"}"#,
                r#"{"type":"magic","action":"spell_list","spells":[]}"#,
                None,
            ),
            (
                r#"{"type":"quests","action":"quest_board","limit":5}"#,
                r#"{"type":"quests","action":"quest_board","quests":[]}"#,
                None,
            ),
            (
                r#"{"type":"research","action":"orihon_read","mode":"range","start":4}"#,
                r#"{"type":"research","action":"orihon_read","entries":[],"end":4,"next":null}"#,
                None,
            ),
            (
                r#"{"type":"research","action":"orihon_read","mode":"search","query":"harbour"}"#,
                r#"{"type":"research","action":"orihon_read","entries":[{"kind":"unit","seq":0,"text":"harbour"}],"end":1,"next":null}"#,
                None,
            ),
            (
                r#"{"type":"research","action":"orihon_status"}"#,
                r#"{"type":"research","action":"orihon_status","mode":"fold"}"#,
                None,
            ),
            (
                r#"{"type":"research","action":"orihon_record","text":"hello"}"#,
                r#"{"type":"research","action":"orihon_record","seq":0,"folded_nodes":1,"digest":"2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"}"#,
                Some("orihon_record"),
            ),
            (
                r#"{"type":"research","action":"orihon_record","text":"hello","origin":{"harness":"omp","harness_session_id":"s","source_turn_id":"s:1","model":"m","said_at":"2026-12-26T13:55:00Z"}}"#,
                r#"{"type":"research","action":"orihon_record","seq":0,"folded_nodes":0,"replayed":true,"digest":"2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"}"#,
                Some("orihon_record"),
            ),
            (
                r#"{"type":"research","action":"orihon_read","mode":"recent","limit":1,"harness":"omp","harness_session_id":"s"}"#,
                r#"{"type":"research","action":"orihon_read","entries":[{"kind":"unit","seq":0,"text":"harbour","origin":{"harness":"omp","harness_session_id":"s"},"recorded_at":"2026-12-26T13:55:00Z"}],"end":1,"next":null}"#,
                None,
            ),
            (
                r#"{"type":"continuity","action":"wake","session":{"harness":"omp","harness_session_id":"s"}}"#,
                r#"{"type":"continuity","action":"wake","boat":null,"unboated":[],"unboated_truncated":false,"recent":[{"kind":"unit","seq":0,"text":"harbour"}]}"#,
                None,
            ),
            (
                r#"{"type":"research","action":"orihon_fold_view","budget_bytes":500,"target_bytes":300,"tail_units":3}"#,
                r#"{"type":"research","action":"orihon_fold_view","view_mode":"growing","end":0,"cut":0,"prefix":"","tail":[],"folded_spans":[],"transitions":0}"#,
                None,
            ),
            (
                r#"{"type":"commons","action":"lessons_evaluate","session_id":"relay","surfaces":[{"surface":"tool","name":"edit","text":"light"}]}"#,
                r#"{"type":"commons","action":"lessons_evaluate","active_project":null,"stages":["build"],"fired":[],"ast_unavailable":0}"#,
                None,
            ),
        ] {
            assert_eq!(
                strict::<ClientCommand>(command)?.receipt_operation(),
                receipt
            );
            strict::<ServerResponse>(response)?;
        }
        Ok(())
    }

    #[test]
    fn responses_preserve_correlation_and_reject_foreign_fields() -> serde_json::Result<()> {
        let mut meta = sample_meta();
        meta.correlation_id = Some(UuidLower::parse(ID).unwrap());

        for wire in [
            r#"{"type":"health","host_api":3,"schema_version":1,"mode":"vault","rooms":1}"#,
            r#"{"type":"spirits","rooms":["study"]}"#,
            r#"{"type":"insula","transitions":9}"#,
            r#"{"type":"subscribed","topic":"recall","sequence":3,"snapshot":[{"type":"recall_delta","hits":[]}]}"#,
            r#"{"type":"unsubscribed","topic":"receipts"}"#,
            r#"{"type":"context_prepared","text":"study"}"#,
            r#"{"type":"portable","reply":{"action":"status","instances":[],"chat_recipient":null}}"#,
            r#"{"type":"recall","hits":[{"id":"1","title":"T","excerpt":"E","score":2.5}]}"#,
            r#"{"type":"remember_write","id":"notes/sample.md"}"#,
            r#"{"type":"amend_memory","id":2}"#,
            r#"{"type":"canon_write","id":3}"#,
            r#"{"type":"hallway_post","sequence":10}"#,
            r#"{"type":"hallway_knock_create","knock_id":"$id"}"#,
            r#"{"type":"hallway_knock_step","knock_id":"$id","status":"claimed"}"#,
            r#"{"type":"docket","quest_id":1,"attempt_id":2}"#,
            r#"{"type":"restart","intent_id":"$id","state":"requested"}"#,
            r#"{"type":"giga_review","candidate_id":5,"state":"dismissed"}"#,
            r#"{"type":"chat_say","turn_id":"$id","phase":"settled"}"#,
            r#"{"type":"orihon_mode_set","mode":"fold"}"#,
            r#"{"type":"spell_cast_record","cast_id":"$id","phase":"delivered"}"#,
            r#"{"type":"worker_step","phase":"working"}"#,
            r#"{"type":"spirit_step","room":"study","state":"active"}"#,
        ] {
            let response = strict::<ServerResponse>(&wire.replace("$id", ID))?;
            let env = ServerEnvelope::response(&meta, response);
            assert_eq!(env.request_id, Some(meta.request_id));
            assert_eq!(env.correlation_id, meta.correlation_id);
            let body = strict::<ServerBody>(&serde_json::to_string(&env.body)?)?;
            assert!(matches!(body, ServerBody::Response(_)));
            assert_eq!(
                strict::<ServerEnvelope>(&serde_json::to_string(&env)?)?,
                env
            );
        }

        strict::<RecallHit>(r#"{"id":"1","title":"T","excerpt":"E","score":2.5}"#)?;
        Ok(())
    }

    #[test]
    fn events_require_projection_metadata_and_strict_payloads() -> serde_json::Result<()> {
        for wire in [
            r#"{"type":"recall_delta","hits":[]}"#,
            r#"{"type":"receipt_delta","request_id":"$id","operation":"canon_write"}"#,
            r#"{"type":"chat_delta","turn_id":"$id","phase":"streaming","text":"hello"}"#,
            r#"{"type":"spirit_changed","room":"garden","state":"retired"}"#,
            r#"{"type":"knock_delivered","knock_id":"$id","from_room":"study"}"#,
        ] {
            let event = strict::<ServerEvent>(&wire.replace("$id", ID))?;
            let meta = EventMeta {
                projection_id: super::Slug::parse("updates").unwrap(),
                sequence: 5,
                state_hash: super::Sha256Hex::parse("b".repeat(64)).unwrap(),
            };
            let body = ServerBody::Event { meta, event };
            let encoded = serde_json::to_string(&body)?;
            assert_eq!(strict::<ServerBody>(&encoded)?, body);
            assert!(
                serde_json::from_str::<ServerBody>(&encoded.replace("meta", "header")).is_err()
            );

            let env = ServerEnvelope {
                version: PROTOCOL_VERSION,
                request_id: None,
                correlation_id: None,
                body,
            };
            assert_eq!(
                strict::<ServerEnvelope>(&serde_json::to_string(&env)?)?,
                env
            );
        }

        Ok(())
    }

    #[test]
    fn server_errors_do_not_leak_credentials_or_invent_request_ids() -> serde_json::Result<()> {
        let mut meta = sample_meta();
        meta.correlation_id = Some(UuidLower::parse(ID).unwrap());

        for header in [Some(&meta), None] {
            let failure = Failure::new(
                FailureClass::Configuration,
                "missing_config",
                "host",
                "Bearer rejected123 postgres://app:password123@db",
            );
            let env = ServerEnvelope::error(header, failure);
            assert_eq!(env.request_id, header.map(|m| m.request_id));
            assert_eq!(env.correlation_id, header.and_then(|m| m.correlation_id));

            let encoded = serde_json::to_string(&env)?;
            assert!(encoded.contains(r#""kind":"error""#));
            assert!(encoded.contains("[REDACTED]"));
            assert!(!encoded.contains("rejected123"));
            assert!(!encoded.contains("password123"));
            assert_eq!(strict::<ServerEnvelope>(&encoded)?, env);
            strict::<ServerBody>(&serde_json::to_string(&env.body)?)?;

            let raw = encoded.replace(
                "Bearer [REDACTED] [REDACTED]",
                "Bearer sensitive123 postgres://app:sensitive456@db",
            );
            assert_ne!(raw, encoded);
            let decoded: ServerEnvelope = serde_json::from_str(&raw)?;
            assert_eq!(decoded, env);
        }

        Ok(())
    }

    #[test]
    fn portable_actions_reject_scope_injection_and_mixed_controls() -> serde_json::Result<()> {
        for request in [
            r#"{"action":"attach","instance_id":"$id","chat_recipient":true}"#,
            r#"{"action":"heartbeat","instance_id":"$id"}"#,
            r#"{"action":"detach","instance_id":"$id"}"#,
            r#"{"action":"status"}"#,
            r#"{"action":"chat_delivery","instance_id":"$id"}"#,
            r#"{"action":"control","instance_id":"$id","control":{"kind":"deliver","text":"hi"}}"#,
        ] {
            strict::<PortableRequest>(&request.replace("$id", ID))?;
        }

        for reply in [
            r#"{"action":"attached","instance_id":"$id","lease_secs":30}"#,
            r#"{"action":"heartbeat","instance_id":"$id","lease_secs":30}"#,
            r#"{"action":"detached","instance_id":"$id"}"#,
            r#"{"action":"status","instances":["$id"],"chat_recipient":"$id"}"#,
            r#"{"action":"chat_delivery","messages":[{"turn_id":"$id","text":"hi"}],"controls":[{"kind":"compact"}]}"#,
            r#"{"action":"control_queued","instance_id":"$id"}"#,
        ] {
            strict::<PortableReply>(&reply.replace("$id", ID))?;
        }

        for control in [
            r#"{"kind":"deliver","text":"hello"}"#,
            r#"{"kind":"interrupt"}"#,
            r#"{"kind":"compact"}"#,
            r#"{"kind":"close"}"#,
            r#"{"kind":"restart"}"#,
        ] {
            strict::<PortableControl>(control)?;
        }

        let mixed =
            r#"{"action":"control","instance_id":"$id","control":{"kind":"close","text":"hi"}}"#;
        assert!(serde_json::from_str::<PortableRequest>(&mixed.replace("$id", ID)).is_err());
        assert!(
            serde_json::from_str::<PortableRequest>(r#"{"action":"status","room":"garden"}"#)
                .is_err()
        );

        Ok(())
    }

    #[test]
    fn context_and_subscription_commands_cannot_issue_receipts() -> serde_json::Result<()> {
        for request in [
            r#"{"type":"subscribe","topic":"recall"}"#,
            r#"{"type":"unsubscribe","topic":"chat"}"#,
            r#"{"type":"prepare_context","query":"find","max_bytes":64}"#,
        ] {
            assert_eq!(strict::<ClientCommand>(request)?.receipt_operation(), None);
        }

        for request in [
            r#"{"type":"subscribe","topic":"admin"}"#,
            r#"{"type":"prepare_context","query":"find","max_bytes":0}"#,
            r#"{"type":"prepare_context","query":"","max_bytes":64}"#,
        ] {
            assert!(
                serde_json::from_str::<ClientCommand>(request).is_err(),
                "{request}"
            );
        }

        Ok(())
    }

    #[test]
    fn evidence_commands_require_an_attempt_or_a_validated_cast() -> serde_json::Result<()> {
        let settle = r#"{"type":"docket_settle_item","quest_id":2,"item_id":3,"verdict":"met","attempt_id":4}"#;
        assert_eq!(
            strict::<ClientCommand>(settle)?.receipt_operation(),
            Some("docket")
        );
        let missing = settle.replace(r#","attempt_id":4"#, "");
        assert!(serde_json::from_str::<ClientCommand>(&missing).is_err());

        let cast = r#"{"type":"spell_cast_evidence",
            "cast":{"cast_id":"$id","spell_id":"sample","honesty":"primary",
                    "phase":"delivered","bounces":0,"target_digest":"$sha"},
            "evidence":{"manifest_targets":1,"covered":1,"not_covered":0,"findings":0,
                        "bad_quotes":0,"verifier":{"status":"not_run"}}}"#
            .replace("$id", ID)
            .replace("$sha", &"b".repeat(64));
        assert_eq!(
            strict::<ClientCommand>(&cast)?.receipt_operation(),
            Some("spell_cast_record")
        );
        let dishonest = cast.replace("primary", "silent_fallback");
        let forged = cast.replace("\"covered\":1", "\"covered\":1,\"enabled\":true");
        assert!(serde_json::from_str::<ClientCommand>(&dishonest).is_err());
        assert!(serde_json::from_str::<ClientCommand>(&forged).is_err());

        Ok(())
    }
}
