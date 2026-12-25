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
    commands::{
        hallway::{HallwayKnockCreate, HallwayKnockStep, HallwayPost},
        memory::{AmendMemory, CanonWrite, LessonWrite, RecallQuery, RememberWrite},
        planes::{DocketAction, GigaReviewCommand, RestartAction},
        runtime::{ChatSay, OrihonModeSet, SpellCastRecord, SpiritStep, WorkerStep},
    },
    ClientCommand, ClientEnvelope, CommandMeta, EventMeta, Failure, FailureClass, PROTOCOL_VERSION,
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
fn every_client_command_variant_round_trips_through_serde_json() {
    let uid = UuidLower::parse("550e8400-e29b-41d4-a716-446655440001").unwrap();
    let sha = Sha256Hex::parse("a".repeat(64)).unwrap();
    let slug = Slug::parse("clean-core").unwrap();
    let id1 = PositiveId::parse(1).unwrap();

    let all: Vec<ClientCommand> = vec![
        ClientCommand::RecallQuery(RecallQuery {
            query: NonEmptyText::parse("athanor architecture").unwrap(),
            limit: NonZeroU16::new(8),
        }),
        ClientCommand::RememberWrite(RememberWrite::Memory {
            title: NonEmptyText::parse("Milestone 1").unwrap(),
            body: NonEmptyText::parse("Pure core landed").unwrap(),
            scope: VisibilityScope::Up { min_elevation: Elevation::parse(2).unwrap() },
            event_date: Some(CalendarDate::parse("2026-12-25").unwrap()),
            supersedes: Some(id1),
        }),
        ClientCommand::RememberWrite(RememberWrite::Lesson(LessonWrite::Coding {
            slug: slug.clone(),
            title: NonEmptyText::parse("T").unwrap(),
            body: NonEmptyText::parse("B").unwrap(),
            tags: vec![slug.clone()],
        })),
        ClientCommand::RememberWrite(RememberWrite::Lesson(LessonWrite::Project {
            project: Slug::parse("the-athanor").unwrap(),
            slug: slug.clone(),
            title: NonEmptyText::parse("T").unwrap(),
            body: NonEmptyText::parse("B").unwrap(),
        })),
        ClientCommand::RememberWrite(RememberWrite::Lesson(LessonWrite::Writing {
            slug: slug.clone(),
            title: NonEmptyText::parse("T").unwrap(),
            body: NonEmptyText::parse("B").unwrap(),
        })),
        ClientCommand::RememberWrite(RememberWrite::Lesson(LessonWrite::Design {
            slug: slug.clone(),
            title: NonEmptyText::parse("T").unwrap(),
            body: NonEmptyText::parse("B").unwrap(),
        })),
        ClientCommand::RememberWrite(RememberWrite::Lesson(LessonWrite::Audio {
            slug: slug.clone(),
            stage: Slug::parse("mix").unwrap(),
            title: NonEmptyText::parse("T").unwrap(),
            body: NonEmptyText::parse("B").unwrap(),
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
            hallway: Slug::parse("family-hallway").unwrap(),
            body: NonEmptyText::parse("hello").unwrap(),
            thread: None,
        }),
        ClientCommand::HallwayKnockCreate(HallwayKnockCreate {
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
        ClientCommand::OrihonModeSet(OrihonModeSet { mode: OrihonMode::Fold }),
        ClientCommand::SpellCastRecord(SpellCastRecord::new(
            uid,
            Slug::parse("locust-swarm").unwrap(),
            ModelHonesty::Primary,
            CastPhase::Delivered,
            0,
            sha.clone(),
        ).unwrap()),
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
        let env = ClientEnvelope { version: PROTOCOL_VERSION, meta: sample_meta(), command: cmd };
        let wire = serde_json::to_string(&env).unwrap();
        let back: ClientEnvelope = serde_json::from_str(&wire).unwrap();
        assert_eq!(back, env);
    }

    let em = EventMeta { projection_id: Slug::parse("recall-policy").unwrap(), sequence: 7, state_hash: sha };
    assert_eq!(serde_json::from_str::<EventMeta>(&serde_json::to_string(&em).unwrap()).unwrap(), em);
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
    assert!(SpellCastRecord::new(
        UuidLower::parse("550e8400-e29b-41d4-a716-446655440001").unwrap(),
        Slug::parse("locust-swarm").unwrap(),
        ModelHonesty::SilentFallback,
        CastPhase::Delivered,
        0,
        Sha256Hex::parse("a".repeat(64)).unwrap(),
    ).is_err());
}

#[test]
fn failure_redacts_wrapped_and_multiline_secrets_and_enforces_retryable() {
    let msg = "line1\n{\"authorization\": \"Bearer secret123\", \"password\": \"jsonpass99\", \"dsn\": \"postgres://u:p@h/db\"}\n(nats://u:p@h) 'sk-99999' password=hunter2 Bearer:abc";
    let f = Failure::new(FailureClass::Unavailable, "pg_down", "akasha", msg);
    assert!(f.retryable());
    assert!(f.message().contains('\n'), "newlines must be preserved");
    for leaked in ["secret123", "jsonpass99", "u:p@h", "sk-99999", "hunter2", "abc"] {
        assert!(!f.message().contains(leaked), "leaked {leaked} in: {}", f.message());
    }
    assert!(f.hop().file.ends_with("wire_contract.rs"));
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
        let out = redact_secrets(raw);
        assert!(!out.contains(must_hide), "leaked {must_hide} from `{raw}` -> `{out}`");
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
