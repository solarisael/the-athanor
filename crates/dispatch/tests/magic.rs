use anyhow::{Result, bail};
use dispatch::{HouseBackend, PgHouse, RoomIdentity};
use hearth::machines::spells::{CastDecision, CastPhase, EvalVerdict};
use hearth_ids::{CommonsOrRoomKey, OperatorKey, RoomKey, Slug};
use protocol::{ClientEnvelope, Failure, FailureClass, ServerResponse, commands::magic::Reply};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const EVAL_ID: &str = "00000000-0000-4000-8000-000000000007";

fn open(pool: &PgPool, room: &str, operator: &str) -> Result<HouseBackend> {
    let identity = RoomIdentity {
        room: RoomKey::parse(room)?,
        operator: Some(OperatorKey::parse(operator)?),
    };
    Ok(HouseBackend::Postgres(PgHouse::new(
        pool.clone(),
        identity,
        Slug::parse("grove")?,
        [5; 32],
    )))
}

async fn setup(pool: &PgPool) -> Result<HouseBackend> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await?;
    insula::install(pool).await?;
    spells::install(pool).await?;
    sqlx::raw_sql(
        "INSERT INTO operators(operator_key,display_name) VALUES ('reader','Reader'),('rival','Rival');
         INSERT INTO spirits(room,operator_key,spirit_name)
         VALUES ('north','reader','North'),('east','reader','East'),('south','rival','South')",
    )
    .execute(pool)
    .await?;

    // The commons grant is the Host's, so the House binding is seeded beneath the door.
    let shared = serde_json::from_value(document("survey", "House survey", None))?;
    spells::upsert_spell(pool, &CommonsOrRoomKey::Commons, &shared, true).await?;
    let chain = ["provider/house".to_owned()];
    let tier = Slug::parse("scout")?;
    spells::upsert_tier_chain(pool, &CommonsOrRoomKey::Commons, &tier, &chain, true).await?;

    open(pool, "north", "reader")
}

fn document(id: &str, purpose: &str, schema: Option<&str>) -> Value {
    json!({
        "id":id,"version":"1.0.0","class":"map-reduce","purpose":purpose,"gitSha":"abc1234",
        "inputsSchema":schema,
        "roles":{"finder":{"tier":"scout","tools":["read"],"promptFile":"finder.md"}},
        "proofCheckers":["file-quote"],"bounceCap":2
    })
}

fn upsert(purpose: &str, schema: &str) -> Value {
    json!({"action":"spell_upsert","enabled":true,"definition":document("survey",purpose,Some(schema))})
}

fn tier(chain: &[&str]) -> Value {
    json!({"action":"spell_tier_chain_upsert","tier":"scout","chain":chain,"strict_models":false})
}

fn eval(spell: &str, fidelity: bool, evidence: &str) -> Value {
    json!({"action":"spell_eval_record","eval_id":EVAL_ID,"spell_id":spell,"git_sha":"abc1234",
        "scorecard":{"fidelityOk":fidelity,"coverageOk":true,"fallbackOk":true,"trials":3,"minTrials":3,
            "recallBps":9000,"baseRecallBps":8000,"fpBps":5,"baseFpBps":5,"evidence":evidence}})
}

fn house(mut command: Value) -> Value {
    command["scope"] = json!("house");
    command
}

fn frame(backend: &HouseBackend, command: Value) -> Result<ClientEnvelope> {
    Ok(serde_json::from_value(json!({
        "meta":{"room":backend.identity().room,"request_id":Uuid::new_v4()},"command":command
    }))?)
}

fn magic(backend: &HouseBackend, mut command: Value) -> Result<ClientEnvelope> {
    command["type"] = json!("magic");
    frame(backend, command)
}

/// Every accepted reply must also survive the strict wire decoder.
async fn ask(backend: &HouseBackend, command: Value) -> Result<Reply> {
    let reply = backend.execute(&magic(backend, command)?).await?;
    let wire = serde_json::to_string(&reply)?;
    assert_eq!(serde_json::from_str::<ServerResponse>(&wire)?, reply);

    match reply {
        ServerResponse::Magic(reply) => Ok(reply),
        other => bail!("expected a magic reply, got {other:?}"),
    }
}

async fn refused(backend: &HouseBackend, command: Value) -> Result<Failure> {
    match backend.execute(&magic(backend, command)?).await {
        Err(failure) => Ok(failure),
        Ok(reply) => bail!("expected a refusal, got {reply:?}"),
    }
}

async fn cast(backend: &HouseBackend) -> Result<Uuid> {
    let id = Uuid::new_v4();
    let command = json!({"type":"spell_cast_evidence",
        "cast":{"cast_id":id,"spell_id":"survey","honesty":"primary","phase":"delivered","bounces":1,"target_digest":"a".repeat(64)},
        "evidence":{"manifest_targets":2,"covered":2,"not_covered":0,"findings":0,"bad_quotes":0,
            "verifier":{"status":"passed","findings_sampled":0,"clean_sampled":1}}});
    backend.execute(&frame(backend, command)?).await?;
    Ok(id)
}

#[sqlx::test(migrations = false)]
async fn room_registry_overrides_the_house_without_writing_it(pool: PgPool) -> Result<()> {
    let north = setup(&pool).await?;
    let list = json!({"action":"spell_list"});
    let tiers = json!({"action":"spell_tier_chains_list"});

    let Reply::SpellList { spells } = ask(&north, list.clone()).await? else {
        bail!("missing spells")
    };
    assert_eq!(spells[0].scope, CommonsOrRoomKey::Commons);

    let schema = r#"{"properties":{"ink":{"enum":[null,true,42,-3,1.25,"blue"]}},"type":"object"}"#;
    let Reply::SpellUpsert { spell } = ask(&north, upsert("North survey", schema)).await? else {
        bail!("missing spell")
    };
    assert_eq!(spell.scope.as_str(), "north");
    let stored = spell
        .definition
        .inputs_schema
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("missing inputs schema"))?;
    assert_eq!(
        serde_json::from_str::<Value>(stored)?,
        serde_json::from_str::<Value>(schema)?
    );
    let kind: String = sqlx::query_scalar(
        "SELECT jsonb_typeof(definition->'inputsSchema') FROM spells WHERE scope='north'",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(kind, "object");

    let Reply::SpellTierChainUpsert { chain } =
        ask(&north, tier(&["provider/a", "provider/b"])).await?
    else {
        bail!("missing chain")
    };
    assert_eq!(chain.chain, ["provider/a", "provider/b"]);
    assert!(!chain.strict_models);

    let mut disabled = upsert("Paused survey", schema);
    disabled["enabled"] = json!(false);
    ask(&north, disabled).await?;
    let Reply::SpellList { spells } = ask(&north, list.clone()).await? else {
        bail!("missing spells")
    };
    assert_eq!(spells.len(), 1);
    assert_eq!(spells[0].definition.purpose.as_str(), "Paused survey");
    assert!(!spells[0].enabled);
    let Reply::SpellTierChainsList { chains } = ask(&north, tiers.clone()).await? else {
        bail!("missing chains")
    };
    assert_eq!(chains, [chain]);

    for command in [
        upsert("Taken", schema),
        tier(&["provider/taken"]),
        eval("survey", true, "{}"),
    ] {
        let failure = refused(&north, house(command)).await?;
        assert_eq!(failure.class(), FailureClass::Forbidden);
        assert_eq!(failure.code(), "commons_authority_required");
    }
    let Reply::SpellList { spells } = ask(&north, house(list)).await? else {
        bail!("missing House spells")
    };
    assert_eq!(spells[0].definition.purpose.as_str(), "House survey");
    let Reply::SpellTierChainsList { chains } = ask(&north, house(tiers)).await? else {
        bail!("missing House chains")
    };
    assert_eq!(chains[0].chain, ["provider/house"]);

    for command in [tier(&[]), json!({"action":"spell_casts_list","limit":501})] {
        assert_eq!(
            refused(&north, command).await?.class(),
            FailureClass::InvalidInput
        );
    }
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn cast_history_stops_at_the_operator(pool: PgPool) -> Result<()> {
    let north = setup(&pool).await?;
    let own = cast(&north).await?;
    let sibling = cast(&open(&pool, "east", "reader")?).await?;
    cast(&open(&pool, "south", "rival")?).await?;

    let recent = json!({"action":"spell_casts_list","spell_id":"survey","limit":10});
    let Reply::SpellCastsList { casts } = ask(&north, recent.clone()).await? else {
        bail!("missing casts")
    };
    assert_eq!(casts.len(), 1);
    assert_eq!(casts[0].cast_id.into_inner(), own);
    assert_eq!(casts[0].phase, CastPhase::Delivered);
    assert_eq!(casts[0].decision, CastDecision::Delivered {});
    assert_eq!(casts[0].policy.max_bounces, 2);
    assert_eq!(casts[0].evidence.covered, 2);

    let Reply::SpellCastsList { casts } = ask(&north, house(recent)).await? else {
        bail!("missing House casts")
    };
    let seen: Vec<_> = casts.iter().map(|cast| cast.cast_id.into_inner()).collect();
    assert_eq!(seen, [sibling, own]);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn eval_verdict_is_derived_and_bound_to_the_room_registry(pool: PgPool) -> Result<()> {
    let north = setup(&pool).await?;
    let latest = json!({"action":"spell_eval_latest","spell_id":"survey"});

    // The House owns this spell, but north has not registered it.
    assert_eq!(
        refused(&north, eval("survey", true, "{}")).await?.class(),
        FailureClass::NotFound
    );
    ask(&north, upsert("North survey", "{}")).await?;
    let Reply::SpellEvalRecord { eval: recorded } =
        ask(&north, eval("survey", false, r#"{"note":"weak quotes"}"#)).await?
    else {
        bail!("missing eval")
    };
    assert_eq!(recorded.verdict, EvalVerdict::Block);
    assert_eq!(recorded.scorecard.evidence, r#"{"note":"weak quotes"}"#);
    assert_eq!(
        refused(&north, eval("survey", true, "{}")).await?.class(),
        FailureClass::Conflict
    );

    let mut other_revision = latest.clone();
    other_revision["git_sha"] = json!("abc1235");
    for (command, expected) in [
        (latest.clone(), Some(recorded)),
        (other_revision, None),
        (house(latest), None),
    ] {
        assert_eq!(
            ask(&north, command).await?,
            Reply::SpellEvalLatest { eval: expected }
        );
    }
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn every_action_refuses_a_wrong_operator_and_a_retired_room(pool: PgPool) -> Result<()> {
    let north = setup(&pool).await?;
    let stranger = open(&pool, "north", "rival")?;
    let actions = [
        json!({"action":"spell_list"}),
        upsert("Late", "{}"),
        json!({"action":"spell_casts_list","limit":10}),
        json!({"action":"spell_tier_chains_list"}),
        tier(&["provider/late"]),
        eval("survey", true, "{}"),
        json!({"action":"spell_eval_latest","spell_id":"survey"}),
    ];

    for action in &actions {
        assert_eq!(
            refused(&stranger, action.clone()).await?.class(),
            FailureClass::Forbidden,
            "{action}"
        );
    }
    sqlx::query("UPDATE spirits SET status='retired', retired_at=now() WHERE room='north'")
        .execute(&pool)
        .await?;
    for action in &actions {
        assert_eq!(
            refused(&north, action.clone()).await?.class(),
            FailureClass::Forbidden,
            "{action}"
        );
    }
    let written: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM spells WHERE scope='north')
              + (SELECT count(*) FROM spell_tier_chains WHERE scope='north')",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(written, 0);
    Ok(())
}
