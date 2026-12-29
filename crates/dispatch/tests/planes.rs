use anyhow::{Context, Result, bail};
use dispatch::{HouseBackend, PgHouse, RoomIdentity};
use hearth::machines::{
    giga::GigaReviewState, hallway_knock::HallwayKnockStatus, restart::RestartState,
    spells::CastPhase,
};
use hearth_ids::{CommonsOrRoomKey, NonEmptyText, OperatorKey, RoomKey, Sha256Hex, Slug};
use protocol::{ClientEnvelope, FailureClass, ServerResponse as Reply};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

async fn setup(pool: &PgPool) -> Result<(HouseBackend, HouseBackend)> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await?;
    insula::install(pool).await?;
    origami::install(pool).await?;
    docket::install(pool).await?;
    restart::install(pool).await?;
    spells::install(pool).await?;
    giga::Store::new(pool.clone()).install().await?;
    sqlx::raw_sql("INSERT INTO operators(operator_key,display_name) VALUES ('reader','Reader');
        INSERT INTO spirits(room,spirit_name,operator_key) VALUES ('east','East','reader'),('west','West','reader');").execute(pool).await?;

    Ok((open(pool, "east").await?, open(pool, "west").await?))
}

async fn open(pool: &PgPool, room: &str) -> Result<HouseBackend> {
    let identity = RoomIdentity {
        room: RoomKey::parse(room)?,
        operator: Some(OperatorKey::parse("reader")?),
    };
    let pg = PgHouse::new(pool.clone(), identity, Slug::parse("lodge")?, [7; 32]);
    pg.provision().await?;
    Ok(HouseBackend::Postgres(pg))
}

async fn reject_wrong_operator(pool: &PgPool, request: &ClientEnvelope) -> Result<()> {
    let identity = RoomIdentity {
        room: request.meta.room.clone(),
        operator: Some(OperatorKey::parse("other")?),
    };
    let wrong = HouseBackend::Postgres(PgHouse::new(
        pool.clone(),
        identity,
        Slug::parse("lodge")?,
        [7; 32],
    ));

    assert_eq!(
        wrong.execute(request).await.unwrap_err().class(),
        FailureClass::Forbidden
    );
    Ok(())
}

async fn reject_retired(
    pool: &PgPool,
    east: &HouseBackend,
    request: &ClientEnvelope,
) -> Result<()> {
    let mut retirement = pool.begin().await?;
    let owner: i32 =
        sqlx::query_scalar("SELECT pg_backend_pid() FROM spirits WHERE room='east' FOR UPDATE")
            .fetch_one(&mut *retirement)
            .await?;
    sqlx::query("UPDATE spirits SET status='retired', retired_at=now() WHERE room='east'")
        .execute(&mut *retirement)
        .await?;

    // Admission sees the last committed row. Observe the actual organ lock
    // wait, not a sleep, a dispatch preflight lock or a foreign-key check.
    let write = east.execute(request);
    tokio::pin!(write);
    let blocked = async {
        loop {
            let waiting: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT FROM pg_locks JOIN pg_stat_activity USING(pid)
                 WHERE datname=current_database() AND xact_start < query_start
                 AND relation='spirits'::regclass AND mode='RowShareLock' AND granted
                 AND $1=ANY(pg_blocking_pids(pid)))",
            )
            .bind(owner)
            .fetch_one(pool)
            .await?;

            if waiting {
                return Ok::<_, sqlx::Error>(());
            }

            tokio::task::yield_now().await;
        }
    };
    tokio::select! {
        result = &mut write => bail!("write completed before retirement: {result:?}"),
        result = tokio::time::timeout(std::time::Duration::from_secs(5), blocked) => result??,
    }
    retirement.commit().await?;
    assert_eq!(write.await.unwrap_err().class(), FailureClass::Forbidden);

    assert_eq!(
        east.execute(request).await.unwrap_err().class(),
        FailureClass::Forbidden
    );
    assert_eq!(east.status().await?, Reply::Insula { transitions: 0 });

    sqlx::query("UPDATE spirits SET status='active', retired_at=NULL WHERE room='east'")
        .execute(pool)
        .await?;
    Ok(())
}

fn frame(room: &str, command: impl serde::Serialize) -> Result<ClientEnvelope> {
    Ok(serde_json::from_value(
        json!({"meta":{"room":room,"request_id":Uuid::new_v4()},"command":command}),
    )?)
}

#[sqlx::test(migrations = false)]
async fn hallway_membership_and_knock_holder_are_independent(pool: PgPool) -> Result<()> {
    let (east, west) = setup(&pool).await?;
    sqlx::raw_sql(
        "INSERT INTO hallway_channels(hallway) VALUES ('foyer');
        INSERT INTO hallway_members(hallway,room) VALUES ('foyer','east');
        INSERT INTO hallway_knock_admission(from_room,to_room) VALUES ('east','west');",
    )
    .execute(&pool)
    .await?;
    let post = json!({"type":"hallway_post","hallway":"foyer","body":"hello"});
    assert!(west.execute(&frame("west", &post)?).await.is_err());
    let message = frame("east", post)?;
    reject_wrong_operator(&pool, &message).await?;
    let posted = east.execute(&message).await?;
    assert_eq!(east.execute(&message).await?, posted);
    let senders: Vec<String> = sqlx::query_scalar("SELECT from_room FROM hallway_messages")
        .fetch_all(&pool)
        .await?;
    assert_eq!(senders, ["east"]);

    let create = frame(
        "east",
        json!({"type":"hallway_knock_create","target_room":"west","prompt":"Check this","ttl_secs":120}),
    )?;
    reject_wrong_operator(&pool, &create).await?;
    let knock_id = create.meta.request_id;
    assert_eq!(
        east.execute(&create).await?,
        Reply::HallwayKnockCreate { knock_id }
    );
    let step = |event: &str| json!({"type":"hallway_knock_step","knock_id":knock_id,"event":event});
    assert!(east.execute(&frame("east", step("claim"))?).await.is_err());
    reject_wrong_operator(&pool, &frame("west", step("claim"))?).await?;
    west.execute(&frame("west", step("claim"))?).await?;
    let start = frame("west", step("settle_started"))?;
    assert!(open(&pool, "west").await?.execute(&start).await.is_err());
    west.clone().execute(&start).await?;
    let complete = frame("west", step("settle_completed"))?;
    assert_eq!(
        west.execute(&complete).await?,
        Reply::HallwayKnockStep {
            knock_id,
            status: HallwayKnockStatus::Completed,
            letter: None
        }
    );
    assert!(west.execute(&complete).await.is_err());
    let states: Vec<String> = sqlx::query_scalar(
        "SELECT to_state FROM insula_transitions WHERE subject_id=$1 ORDER BY id",
    )
    .bind(knock_id.into_inner().to_string())
    .fetch_all(&pool)
    .await?;
    assert_eq!(states, ["claimed", "started", "completed"]);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn restart_requires_the_right_operation_room_and_requesting_instance(
    pool: PgPool,
) -> Result<()> {
    let (east, west) = setup(&pool).await?;
    let digests:Vec<String>=sqlx::query_scalar("SELECT encode(digest,'hex') FROM restart_capabilities WHERE principal='east' AND operation IN ('exit','request') ORDER BY operation").fetch_all(&pool).await?;
    let request = |digest: &str| json!({"type":"restart","action":"request","reason":"reload","capability_digest":digest});
    let refused = west
        .execute(&frame("west", request(&digests[1]))?)
        .await
        .unwrap_err();
    assert_eq!(refused.class(), FailureClass::NotPermitted);
    assert!(!serde_json::to_string(&refused)?.contains(&digests[1]));
    assert!(
        east.execute(&frame("east", request(&digests[0]))?)
            .await
            .is_err()
    );
    let start = frame("east", request(&digests[1]))?;
    reject_wrong_operator(&pool, &start).await?;
    let intent_id = start.meta.request_id;
    assert_eq!(
        east.execute(&start).await?,
        Reply::Restart {
            intent_id,
            state: RestartState::Requested
        }
    );
    let advance = |event: &str| {
        frame(
            "east",
            json!({"type":"restart","action":"transition","intent_id":intent_id,"event":event,"proof_digest":digests[0]}),
        )
    };
    let arm = advance("arm_exit")?;
    assert!(open(&pool, "east").await?.execute(&arm).await.is_err());
    assert_eq!(
        east.execute(&arm).await?,
        Reply::Restart {
            intent_id,
            state: RestartState::Exiting
        }
    );
    assert_eq!(
        east.execute(&advance("keeper_claim")?)
            .await
            .unwrap_err()
            .class(),
        FailureClass::NotPermitted
    );
    assert_eq!(
        east.execute(&advance("fail")?).await?,
        Reply::Restart {
            intent_id,
            state: RestartState::Failed
        }
    );
    assert_eq!(east.status().await?, Reply::Insula { transitions: 2 });
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn only_the_goal_owner_can_post_or_abandon_its_draft(pool: PgPool) -> Result<()> {
    let (east, west) = setup(&pool).await?;
    let goal:i64 = sqlx::query_scalar("INSERT INTO docket_goals(slug,title,owner_room) VALUES ('audit','Audit','east') RETURNING goal_id").fetch_one(&pool).await?;
    let post = json!({"type":"docket","action":"post_quest","goal_id":goal,"slug":"sweep","title":"Sweep"});
    assert!(west.execute(&frame("west", &post)?).await.is_err());
    let draft = frame("east", post)?;
    reject_wrong_operator(&pool, &draft).await?;
    let posted = east.execute(&draft).await?;
    let Reply::Docket { quest_id, .. } = posted else {
        bail!("missing draft")
    };
    assert_eq!(east.execute(&draft).await?, posted);
    let abandon =
        json!({"type":"docket","action":"abandon","quest_id":quest_id,"reason":"No longer needed"});
    assert!(west.execute(&frame("west", &abandon)?).await.is_err());
    east.execute(&frame("east", abandon)?).await?;
    let state: String = sqlx::query_scalar("SELECT state FROM docket_quests WHERE quest_id=$1")
        .bind(quest_id)
        .fetch_one(&pool)
        .await?;
    assert_eq!(state, "abandoned");
    assert_eq!(east.status().await?, Reply::Insula { transitions: 1 });
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn committed_claims_and_attempts_reach_insula_but_retries_do_not(pool: PgPool) -> Result<()> {
    let (east, west) = setup(&pool).await?;
    sqlx::raw_sql(
        "INSERT INTO docket_goals(slug,title,owner_room) VALUES ('proof','Proof','east');
         UPDATE docket_goals SET status='active';
         INSERT INTO docket_quests(goal_id,slug,title) SELECT goal_id,'check','Check' FROM docket_goals;
         INSERT INTO docket_items(quest_id,criterion) SELECT quest_id,'verified' FROM docket_quests;
         UPDATE docket_quests SET state='offered', acceptance_digest=docket_policy_digest(quest_id);",
    )
    .execute(&pool)
    .await?;
    let quest_id: i64 = sqlx::query_scalar("SELECT quest_id FROM docket_quests")
        .fetch_one(&pool)
        .await?;
    let claim = frame(
        "west",
        json!({"type":"docket","action":"claim","quest_id":quest_id}),
    )?;
    let first = west.execute(&claim).await?;
    assert_eq!(west.execute(&claim).await?, first);
    assert_eq!(west.status().await?, Reply::Insula { transitions: 1 });

    let abandon = frame(
        "east",
        json!({
            "type":"docket","action":"abandon","quest_id":quest_id,"reason":"Cancelled"
        }),
    )?;
    let cancelled = east.execute(&abandon).await?;
    assert_eq!(east.execute(&abandon).await?, cancelled);
    let machines: Vec<String> =
        sqlx::query_scalar("SELECT machine FROM insula_transitions ORDER BY id")
            .fetch_all(&pool)
            .await?;
    assert_eq!(machines, ["docket_quest", "docket_attempt", "docket_quest"]);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn giga_review_is_room_scoped_and_cannot_promote_without_a_destination(
    pool: PgPool,
) -> Result<()> {
    let (east, west) = setup(&pool).await?;
    let store = giga::Store::new(pool.clone());
    let room = &east.identity().room;
    let capture = giga::Capture {
        session: NonEmptyText::parse("source-session")?,
        key: NonEmptyText::parse("window")?,
        sources: vec![giga::Source {
            id: NonEmptyText::parse("source")?,
            role: giga::SourceRole::User,
            text: "abc".into(),
            sha256: Sha256Hex::parse(
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            )?,
        }],
    };
    let id = store.capture(room, &capture).await?;
    let lease = store.claim(room).await?.lease.context("missing capture")?;
    let draft = giga::CandidateDraft {
        summary: NonEmptyText::parse("letters")?,
        proof_ids: vec![NonEmptyText::parse("source")?],
    };
    store
        .settle(room, lease, giga::Settlement::Complete(vec![draft]))
        .await?;
    let candidate: i64 =
        sqlx::query_scalar("SELECT candidate_id FROM giga_candidates WHERE event_id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await?;
    let review = |event: &str| json!({"type":"giga_review","candidate_id":candidate,"event":event});
    assert!(
        west.execute(&frame("west", review("dismiss"))?)
            .await
            .is_err()
    );
    assert!(
        east.execute(&frame("east", review("promote"))?)
            .await
            .is_err()
    );
    let park = frame("east", review("park_curio"))?;
    reject_wrong_operator(&pool, &park).await?;
    reject_retired(&pool, &east, &park).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM giga_reviews")
            .fetch_one(&pool)
            .await?,
        0
    );

    let response = east.execute(&park).await?;
    assert!(matches!(
        response,
        Reply::GigaReview {
            state: GigaReviewState::Curio,
            ..
        }
    ));
    assert_eq!(east.status().await?, Reply::Insula { transitions: 1 });
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn cast_claim_requires_matching_runner_evidence(pool: PgPool) -> Result<()> {
    let (east, _) = setup(&pool).await?;
    let spell = serde_json::from_value(
        json!({"id":"survey","version":"1.0.0","class":"map-reduce","purpose":"Audit",
        "roles":{"finder":{"tier":"reader","tools":["read"],"promptFile":"finder.md"}},"proofCheckers":["file-quote"],"bounceCap":2}),
    )?;
    spells::upsert_spell(&pool, &CommonsOrRoomKey::Commons, &spell, true).await?;
    let cast = json!({"cast_id":Uuid::new_v4(),"spell_id":"survey","phase":"delivered","honesty":"primary","bounces":0,"target_digest":"a".repeat(64)});
    let mut bare = cast.clone();
    bare["type"] = json!("spell_cast_record");
    assert_eq!(
        east.execute(&frame("east", bare)?)
            .await
            .unwrap_err()
            .class(),
        FailureClass::PreconditionFailed
    );
    let report = |covered: u32| {
        frame(
            "east",
            json!({"type":"spell_cast_evidence","cast":cast,"evidence":{
        "manifest_targets":2,"covered":covered,"not_covered":0,"findings":0,"bad_quotes":0,
        "verifier":{"status":"passed","findings_sampled":0,"clean_sampled":1}}}),
        )
    };
    assert!(east.execute(&report(1)?).await.is_err());
    let valid = report(2)?;
    reject_wrong_operator(&pool, &valid).await?;
    reject_retired(&pool, &east, &valid).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM spell_casts")
            .fetch_one(&pool)
            .await?,
        0
    );

    let response = east.execute(&valid).await?;
    assert!(matches!(
        response,
        Reply::SpellCastRecord {
            phase: CastPhase::Delivered,
            ..
        }
    ));
    assert_eq!(east.status().await?, Reply::Insula { transitions: 1 });
    Ok(())
}
