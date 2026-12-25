use hearth::machines::spells::{CastPhase, EvalDecisionInput, ModelHonesty};
use hearth_ids::{CommonsOrRoomKey, RoomKey, Sha256Hex, Slug, UuidLower};
use protocol::commands::runtime::SpellCastRecord;
use serde_json::{Map, json};
use spells::*;
use sqlx::PgPool;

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
        record_cast(&pool, &forge, &delivered).await.unwrap().phase,
        "delivered"
    );
    assert_eq!(
        record_cast(&pool, &other, &refused).await.unwrap().phase,
        "refused"
    );
    let duplicate = record_cast(&pool, &forge, &delivered).await.unwrap_err();
    assert_db_code(duplicate, "23505");
    let private = cast(
        3,
        Slug::parse("secret").unwrap(),
        ModelHonesty::Primary,
        CastPhase::Delivered,
    )
    .unwrap();
    assert_db_code(
        record_cast(&pool, &forge, &private).await.unwrap_err(),
        "23502",
    );
    let visible = list_recent_casts(&pool, Some(&forge), Some(&slug), 10)
        .await
        .unwrap();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].cast_id, uuid(1).into_inner());
    assert_eq!(visible[0].registry_scope, house.as_str());
    assert_eq!(
        list_recent_casts(&pool, None, None, 10)
            .await
            .unwrap()
            .len(),
        2
    );
    assert!(matches!(
        list_recent_casts(&pool, None, None, 0).await,
        Err(Error::Invalid(_))
    ));

    let mut tx = pool.begin().await.unwrap();
    sqlx::query("UPDATE spell_casts SET bounces=9")
        .execute(&mut *tx)
        .await
        .unwrap_err();
    tx.rollback().await.unwrap();
    assert_eq!(
        list_recent_casts(&pool, Some(&forge), None, 1)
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

    assert_db_code(
        record_cast(&pool, &room, &cast(1, CastPhase::Delivered, 0))
            .await
            .unwrap_err(),
        "23502",
    );
    assert_eq!(
        record_cast(&pool, &room, &cast(2, CastPhase::Refused, 2))
            .await
            .unwrap()
            .registry_scope,
        "forge"
    );
    upsert_spell(&pool, &scope, &def, true).await.unwrap();
    assert_db_code(
        record_cast(&pool, &room, &cast(3, CastPhase::Delivered, 2))
            .await
            .unwrap_err(),
        "23502",
    );
    assert_eq!(
        record_cast(&pool, &room, &cast(4, CastPhase::Delivered, 1))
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
    assert_eq!(
        selected.scorecard["evidence"]["note"],
        "reviewed 'baseline'"
    );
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

fn assert_db_code(error: Error, expected: &str) {
    let Error::Database(sqlx::Error::Database(error)) = error else {
        panic!("expected PostgreSQL refusal: {error:?}");
    };
    assert_eq!(error.code().as_deref(), Some(expected));
}
