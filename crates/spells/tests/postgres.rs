use hearth::machines::spells::{CastDecision, RefuseReason, VerifierStatus};
use hearth::machines::spells::{CastPhase, EvalDecisionInput, ModelHonesty};
use hearth_ids::{CommonsOrRoomKey, OperatorKey, RoomKey, Sha256Hex, Slug, UuidLower};
use protocol::commands::runtime::SpellCastRecord;
use serde_json::{Map, json};
use spells::*;
use sqlx::PgPool;

fn verified() -> CastEvidence {
    CastEvidence {
        manifest_targets: 2,
        covered: 2,
        not_covered: 0,
        findings: 0,
        bad_quotes: 0,
        verifier: VerifierStatus::Passed {
            findings_sampled: 0,
            clean_sampled: 1,
        },
    }
}

async fn setup(pool: &PgPool) {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await
        .unwrap();
    install(pool).await.unwrap();
    install(pool).await.unwrap();
    sqlx::raw_sql("INSERT INTO operators(operator_key,display_name) VALUES ('op','Operator');
        INSERT INTO spirits(room,spirit_name,operator_key) VALUES ('forge','Forge','op'),('other','Other','op');")
        .execute(pool).await.unwrap();
}

fn definition(id: &str, purpose: &str) -> SpellDefinition {
    serde_json::from_value(json!({
        "id":id,"version":"1.0.0","class":"map-reduce","purpose":purpose,
        "roles":{"finder":{"tier":"swarm-cheap","tools":["read"],"promptFile":"finder.md"}},
        "proofCheckers":["file-quote"],"bounceCap":3
    }))
    .unwrap()
}

#[sqlx::test(migrations = false)]
async fn room_bindings_override_only_their_own_keys(pool: PgPool) {
    setup(&pool).await;
    let house = CommonsOrRoomKey::Commons;
    let forge = CommonsOrRoomKey::parse("forge").unwrap();
    let other = CommonsOrRoomKey::parse("other").unwrap();
    upsert_spell(&pool, &house, &definition("survey", "House survey"), true)
        .await
        .unwrap();
    upsert_spell(&pool, &house, &definition("walk", "Walk"), true)
        .await
        .unwrap();
    upsert_spell(&pool, &forge, &definition("survey", "Forge survey"), true)
        .await
        .unwrap();
    upsert_spell(
        &pool,
        &forge,
        &definition("survey", "Paused forge survey"),
        false,
    )
    .await
    .unwrap();
    upsert_spell(&pool, &other, &definition("secret", "Other-only"), true)
        .await
        .unwrap();
    let rows = list_effective_spells(&pool, &forge).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].definition.purpose.as_str(), "Paused forge survey");
    assert!(!rows[0].enabled);
    assert_eq!(rows[1].definition.id.as_str(), "walk");
    assert!(list_effective_spells(&pool, &house).await.unwrap()[0].enabled);

    let tier = Slug::parse("swarm-cheap").unwrap();
    let fallback = Slug::parse("verifier-sharp").unwrap();
    let house_chain = [
        "provider/model-primary".to_owned(),
        "provider/model-backup".to_owned(),
    ];
    upsert_tier_chain(&pool, &house, &tier, &house_chain, true)
        .await
        .unwrap();
    upsert_tier_chain(&pool, &house, &fallback, &house_chain, true)
        .await
        .unwrap();
    upsert_tier_chain(&pool, &forge, &tier, &house_chain, false)
        .await
        .unwrap();
    let room_chain = ["provider/room-model".to_owned()];
    upsert_tier_chain(&pool, &forge, &tier, &room_chain, false)
        .await
        .unwrap();
    assert!(matches!(
        upsert_tier_chain(&pool, &forge, &tier, &[], true).await,
        Err(Error::Invalid(_))
    ));
    let chains = resolve_tier_chains(&pool, &forge).await.unwrap();
    assert_eq!(chains[0].chain_json.0, room_chain);
    assert!(!chains[0].strict_models);
    assert_eq!(chains[1].chain_json.0, house_chain);
    assert_eq!(
        resolve_tier_chains(&pool, &other).await.unwrap()[0]
            .chain_json
            .0,
        house_chain
    );
}

fn operator() -> OperatorKey {
    OperatorKey::parse("op").unwrap()
}

fn uuid(last: u8) -> UuidLower {
    UuidLower::parse(&format!("00000000-0000-4000-8000-{last:012}")).unwrap()
}

#[sqlx::test(migrations = false)]
async fn casts_are_terminal_room_bound_and_immutable(pool: PgPool) {
    setup(&pool).await;
    let forge = RoomKey::parse("forge").unwrap();
    let other = RoomKey::parse("other").unwrap();
    let house = CommonsOrRoomKey::Commons;
    let slug = Slug::parse("survey").unwrap();
    upsert_spell(&pool, &house, &definition("survey", "House survey"), true)
        .await
        .unwrap();
    upsert_spell(
        &pool,
        &CommonsOrRoomKey::Room(other.clone()),
        &definition("secret", "Other-only"),
        true,
    )
    .await
    .unwrap();
    let digest = Sha256Hex::parse("a".repeat(64)).unwrap();
    let cast = |id, spell, honesty, phase| {
        SpellCastRecord::new(uuid(id), spell, honesty, phase, 0, digest.clone())
    };
    assert!(
        cast(
            1,
            slug.clone(),
            ModelHonesty::SilentFallback,
            CastPhase::Delivered
        )
        .is_err()
    );
    assert!(cast(1, slug.clone(), ModelHonesty::Primary, CastPhase::Retrying).is_err());
    let delivered = cast(1, slug.clone(), ModelHonesty::Primary, CastPhase::Delivered).unwrap();
    let refused = cast(
        2,
        slug.clone(),
        ModelHonesty::SilentFallback,
        CastPhase::Refused,
    )
    .unwrap();
    assert_eq!(
        record_cast(&pool, &forge, &delivered, verified())
            .await
            .unwrap()
            .phase,
        "delivered"
    );
    assert_eq!(
        record_cast(&pool, &other, &refused, verified())
            .await
            .unwrap()
            .phase,
        "refused"
    );
    let duplicate = record_cast(&pool, &forge, &delivered, verified())
        .await
        .unwrap_err();
    assert_db_code(duplicate, "23505");
    let private = cast(
        3,
        Slug::parse("secret").unwrap(),
        ModelHonesty::Primary,
        CastPhase::Delivered,
    )
    .unwrap();
    assert!(matches!(
        record_cast(&pool, &forge, &private, verified()).await,
        Err(Error::Invalid(_))
    ));
    let visible = list_recent_casts(&pool, &operator(), Some(&forge), Some(&slug), 10)
        .await
        .unwrap();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].cast_id, uuid(1).into_inner());
    assert_eq!(visible[0].registry_scope, house.as_str());
    assert_eq!(
        list_recent_casts(&pool, &operator(), None, None, 10)
            .await
            .unwrap()
            .len(),
        2
    );
    assert!(matches!(
        list_recent_casts(&pool, &operator(), None, None, 0).await,
        Err(Error::Invalid(_))
    ));

    let mut tx = pool.begin().await.unwrap();
    sqlx::query("UPDATE spell_casts SET bounces=9")
        .execute(&mut *tx)
        .await
        .unwrap_err();
    tx.rollback().await.unwrap();
    assert_eq!(
        list_recent_casts(&pool, &operator(), Some(&forge), None, 1)
            .await
            .unwrap()[0]
            .bounces,
        0
    );
}

#[sqlx::test(migrations = false)]
async fn cast_cannot_bypass_room_disable_or_bounce_limit(pool: PgPool) {
    setup(&pool).await;
    let room = RoomKey::parse("forge").unwrap();
    let scope = CommonsOrRoomKey::Room(room.clone());
    let mut def = definition("survey", "Survey");
    upsert_spell(&pool, &CommonsOrRoomKey::Commons, &def, true)
        .await
        .unwrap();
    def.bounce_cap = 1;
    upsert_spell(&pool, &scope, &def, false).await.unwrap();
    let cast = |id, phase, n| {
        SpellCastRecord::new(
            uuid(id),
            def.id.clone(),
            ModelHonesty::Primary,
            phase,
            n,
            Sha256Hex::parse("a".repeat(64)).unwrap(),
        )
        .unwrap()
    };

    assert!(matches!(
        record_cast(&pool, &room, &cast(1, CastPhase::Delivered, 0), verified()).await,
        Err(Error::SpellDisabled)
    ));
    for bounces in [0, 2] {
        assert!(matches!(
            record_cast(
                &pool,
                &room,
                &cast(2, CastPhase::Refused, bounces),
                verified()
            )
            .await,
            Err(Error::SpellDisabled)
        ));
    }
    assert!(
        list_recent_casts(&pool, &operator(), Some(&room), None, 10)
            .await
            .unwrap()
            .is_empty()
    );
    upsert_spell(&pool, &scope, &def, true).await.unwrap();
    assert!(matches!(
        record_cast(&pool, &room, &cast(3, CastPhase::Delivered, 2), verified()).await,
        Err(Error::Invalid(_))
    ));
    assert_eq!(
        record_cast(&pool, &room, &cast(4, CastPhase::Delivered, 1), verified())
            .await
            .unwrap()
            .registry_scope,
        "forge"
    );
}

#[sqlx::test(migrations = false)]
async fn evals_bind_to_scope_and_revision_and_keep_hearth_verdict(pool: PgPool) {
    setup(&pool).await;
    let house = CommonsOrRoomKey::Commons;
    let forge = CommonsOrRoomKey::parse("forge").unwrap();
    let slug = Slug::parse("survey").unwrap();
    let def = definition("survey", "Survey");
    upsert_spell(&pool, &house, &def, true).await.unwrap();
    let decision = EvalDecisionInput {
        fidelity_ok: true,
        coverage_ok: true,
        fallback_ok: true,
        trials: 3,
        min_trials: 3,
        recall_bps: 9000,
        base_recall_bps: 8000,
        fp_bps: 10,
        base_fp_bps: 5,
    };
    let evidence = Map::from_iter([("note".into(), json!("reviewed 'baseline'"))]);
    let mut run = EvalRun {
        id: uuid(1),
        spell: &slug,
        git_sha: "abc1234",
        decision,
        evidence: &evidence,
    };
    assert_db_code(
        record_eval_run(&pool, &forge, &run).await.unwrap_err(),
        "23503",
    );
    assert_eq!(
        record_eval_run(&pool, &house, &run).await.unwrap().verdict,
        "escalate"
    );
    run.id = uuid(2);
    for (fp, base) in [(10_001, 0), (0, 10_001)] {
        run.decision.fp_bps = fp;
        run.decision.base_fp_bps = base;
        assert!(matches!(
            record_eval_run(&pool, &house, &run).await,
            Err(Error::Invalid(_))
        ));
    }
    run.decision = decision;
    run.git_sha = "abc1235";
    run.decision.fidelity_ok = false;
    assert_eq!(
        record_eval_run(&pool, &house, &run).await.unwrap().verdict,
        "block"
    );
    let selected = latest_eval_run(&pool, &house, &slug, Some("abc1234"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(selected.verdict, "escalate");
    assert_eq!(selected.registry_scope, house.as_str());
    assert_eq!(selected.scorecard.evidence["note"], "reviewed 'baseline'");
    assert_eq!(
        latest_eval_run(&pool, &house, &slug, None)
            .await
            .unwrap()
            .unwrap()
            .eval_id,
        uuid(2).into_inner()
    );
    assert!(
        latest_eval_run(&pool, &forge, &slug, None)
            .await
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        latest_eval_run(&pool, &house, &slug, Some("abc' --")).await,
        Err(Error::Invalid(_))
    ));
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("TRUNCATE spell_eval_runs")
        .execute(&mut *tx)
        .await
        .unwrap_err();
    tx.rollback().await.unwrap();
    assert!(
        latest_eval_run(&pool, &house, &slug, None)
            .await
            .unwrap()
            .is_some()
    );
}

#[sqlx::test(migrations = false)]
async fn receipt_requires_matching_evidence_and_effective_strictness(pool: PgPool) {
    setup(&pool).await;
    let room = RoomKey::parse("forge").unwrap();
    let house = CommonsOrRoomKey::Commons;
    let def = definition("survey", "Survey");
    upsert_spell(&pool, &house, &def, true).await.unwrap();
    let tier = Slug::parse("swarm-cheap").unwrap();
    let chain = ["provider/model".to_owned()];
    upsert_tier_chain(&pool, &house, &tier, &chain, true)
        .await
        .unwrap();

    let cast = |id, honesty, phase| {
        SpellCastRecord::new(
            uuid(id),
            def.id.clone(),
            honesty,
            phase,
            0,
            Sha256Hex::parse("a".repeat(64)).unwrap(),
        )
        .unwrap()
    };
    let clean = cast(1, ModelHonesty::Primary, CastPhase::Delivered);
    let partial = CastEvidence {
        covered: 1,
        not_covered: 1,
        ..verified()
    };
    for evidence in [
        partial,
        CastEvidence {
            covered: 0,
            ..verified()
        },
        CastEvidence {
            bad_quotes: 1,
            ..verified()
        },
        CastEvidence {
            verifier: VerifierStatus::Failed {},
            ..verified()
        },
        CastEvidence {
            findings: 1,
            ..verified()
        },
    ] {
        assert!(matches!(
            record_cast(&pool, &room, &clean, evidence).await,
            Err(Error::Invalid(_))
        ));
    }

    let degraded = cast(2, ModelHonesty::Primary, CastPhase::Degraded);
    assert!(matches!(
        record_cast(&pool, &room, &degraded, verified()).await,
        Err(Error::Invalid(_))
    ));
    record_cast(&pool, &room, &degraded, partial).await.unwrap();
    let unknown = cast(3, ModelHonesty::Unverifiable, CastPhase::Degraded);
    assert!(matches!(
        record_cast(&pool, &room, &unknown, verified()).await,
        Err(Error::Invalid(_))
    ));
    let rejected = cast(4, ModelHonesty::Unverifiable, CastPhase::Refused);
    let refusal = record_cast(&pool, &room, &rejected, verified())
        .await
        .unwrap();
    assert_eq!(
        refusal.receipt.decision,
        CastDecision::Refused {
            reason: RefuseReason::Unverifiable
        }
    );

    let local = CommonsOrRoomKey::Room(room.clone());
    upsert_tier_chain(&pool, &local, &tier, &chain, false)
        .await
        .unwrap();
    let accepted = record_cast(&pool, &room, &unknown, verified())
        .await
        .unwrap();
    assert!(!accepted.receipt.policy.strict_models);
    assert_eq!(accepted.registry_scope, "house");
    assert_eq!(
        list_recent_casts(&pool, &operator(), Some(&room), None, 10)
            .await
            .unwrap()
            .len(),
        3
    );
}

#[sqlx::test(migrations = false)]
async fn invalid_revision_or_escaping_suite_cannot_replace_a_spell(pool: PgPool) {
    setup(&pool).await;
    let scope = CommonsOrRoomKey::Commons;
    let mut def = definition("audit", "Audit");
    def.version = hearth_ids::NonEmptyText::parse("1.2.3-rc.1+build.01").unwrap();
    upsert_spell(&pool, &scope, &def, true).await.unwrap();
    for invalid in ["0", "01", "1.2.3-01", "1.2.3+", "1.2.3-rc..2"] {
        def.version = hearth_ids::NonEmptyText::parse(invalid).unwrap();
        assert!(matches!(
            upsert_spell(&pool, &scope, &def, false).await,
            Err(Error::Invalid(_))
        ));
    }
    def.version = hearth_ids::NonEmptyText::parse("2").unwrap();
    def.eval_suite = Some(hearth_ids::NonEmptyText::parse("nested/../other").unwrap());
    assert!(matches!(
        upsert_spell(&pool, &scope, &def, false).await,
        Err(Error::Invalid(_))
    ));
    assert!(list_effective_spells(&pool, &scope).await.unwrap()[0].enabled);
}

fn assert_db_code(error: Error, expected: &str) {
    let Error::Database(sqlx::Error::Database(error)) = error else {
        panic!("expected PostgreSQL refusal: {error:?}");
    };
    assert_eq!(error.code().as_deref(), Some(expected));
}

#[sqlx::test(migrations = false)]
async fn install_preserves_unscoped_history_without_claiming_it(pool: PgPool) {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql("INSERT INTO operators(operator_key,display_name) VALUES ('op','Operator');
        INSERT INTO spirits(room,spirit_name,operator_key) VALUES ('forge','Forge','op');
        INSERT INTO spells(spell_id,scope,definition) VALUES ('survey','house','{}');
        INSERT INTO spell_casts(cast_id,room,spell_id,honesty,phase,bounces,target_digest)
        VALUES(gen_random_uuid(),'forge','survey','primary','delivered',0,repeat('a',64));
        INSERT INTO spell_eval_runs(eval_id,spell_id,verdict,scorecard) VALUES(gen_random_uuid(),'survey','allow','{}')")
        .execute(&pool).await.unwrap();
    install(&pool).await.unwrap();
    install(&pool).await.unwrap();
    let preserved:(i64,i64)=sqlx::query_as("SELECT (SELECT count(*) FROM spell_casts WHERE receipt IS NULL),(SELECT count(*) FROM spell_eval_runs WHERE git_sha IS NULL)").fetch_one(&pool).await.unwrap();
    assert_eq!(preserved, (1, 1));
    assert!(
        list_recent_casts(&pool, &operator(), None, None, 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        latest_eval_run(
            &pool,
            &CommonsOrRoomKey::Commons,
            &Slug::parse("survey").unwrap(),
            None
        )
        .await
        .unwrap()
        .is_none()
    );
}

#[sqlx::test(migrations = false)]
async fn sql_rejects_even_an_accurately_snapshot_disabled_policy(pool: PgPool) {
    setup(&pool).await;
    let def = definition("survey", "Survey");
    let scope = CommonsOrRoomKey::Commons;
    let insert="INSERT INTO spell_casts(cast_id,room,spell_id,honesty,phase,bounces,target_digest,registry_scope,receipt)
        SELECT gen_random_uuid(),'forge','survey','primary','refused',4,repeat('b',64),registry_scope,
            jsonb_build_object('policy',to_jsonb(p),'evidence',$1::jsonb,'decision',$2::jsonb)
        FROM spell_cast_policy('forge','survey') p";
    let write = || {
        sqlx::query(insert)
            .bind(json!(verified()))
            .bind(json!({"outcome":"refused","reason":"bounce_limit"}))
            .execute(&pool)
    };
    upsert_spell(&pool, &scope, &def, true).await.unwrap();
    assert_eq!(write().await.unwrap().rows_affected(), 1);
    upsert_spell(&pool, &scope, &def, false).await.unwrap();
    assert_db_code(write().await.unwrap_err().into(), "23514");
}
