use anyhow::{Result, bail};
use dispatch::{HouseBackend, PgHouse, RoomIdentity};
use hearth::machines::docket::{AcceptanceVerdict, AttemptState, QuestState};
use hearth_ids::{OperatorKey, RoomKey, Slug};
use protocol::{
    ClientEnvelope, FailureClass, ServerResponse,
    commands::quests::{Reply, ReportOutcome},
};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

// The import keeps legacy UUIDs as slugs, which `Slug` itself refuses.
const IMPORTED_SLUG: &str = "3f57b0e2-d61f-44a7-b9fa-bbe7577b3d39";

struct Board {
    east: HouseBackend,
    west: HouseBackend,
    quest: i64,
    items: Vec<i64>,
}

async fn open(pool: &PgPool, room: &str) -> Result<HouseBackend> {
    let house = house(pool, room, "reader")?;
    house.provision().await?;
    Ok(HouseBackend::Postgres(house))
}

fn house(pool: &PgPool, room: &str, operator: &str) -> Result<PgHouse> {
    let identity = RoomIdentity {
        room: RoomKey::parse(room)?,
        operator: Some(OperatorKey::parse(operator)?),
    };
    Ok(PgHouse::new(
        pool.clone(),
        identity,
        Slug::parse("lodge")?,
        [7; 32],
    ))
}

async fn setup(pool: &PgPool) -> Result<Board> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await?;
    insula::install(pool).await?;
    docket::install(pool).await?;
    restart::install(pool).await?;
    sqlx::raw_sql(
        "INSERT INTO operators(operator_key,display_name) VALUES ('reader','Reader');
         INSERT INTO spirits(room,spirit_name,operator_key)
         VALUES ('east','East','reader'),('west','West','reader');",
    )
    .execute(pool)
    .await?;
    let east = open(pool, "east").await?;
    let west = open(pool, "west").await?;

    sqlx::raw_sql(
        "INSERT INTO docket_goals(slug,title,owner_room) VALUES ('proof','Proof','east');
         UPDATE docket_goals SET status='active';",
    )
    .execute(pool)
    .await?;
    let (quest, items) = draft(pool, IMPORTED_SLUG).await?;
    Ok(Board {
        east,
        west,
        quest,
        items,
    })
}

async fn draft(pool: &PgPool, slug: &str) -> Result<(i64, Vec<i64>)> {
    let quest = sqlx::query_scalar(
        "INSERT INTO docket_quests(goal_id,slug,title)
         SELECT goal_id,$1,'Check the lamp' FROM docket_goals RETURNING quest_id",
    )
    .bind(slug)
    .fetch_one(pool)
    .await?;
    let items = sqlx::query_scalar(
        "INSERT INTO docket_items(quest_id,criterion)
         VALUES ($1,'lit'),($1,'clean') RETURNING item_id",
    )
    .bind(quest)
    .fetch_all(pool)
    .await?;

    Ok((quest, items))
}

async fn offer(pool: &PgPool, quest: i64) -> Result<()> {
    sqlx::query(
        "UPDATE docket_quests SET state='offered',acceptance_digest=docket_policy_digest(quest_id)
         WHERE quest_id=$1",
    )
    .bind(quest)
    .execute(pool)
    .await?;
    Ok(())
}

fn frame(room: &str, command: Value) -> Result<ClientEnvelope> {
    Ok(serde_json::from_value(json!({
        "meta":{"room":room,"request_id":Uuid::new_v4()},"command":command
    }))?)
}

fn board() -> Value {
    json!({"type":"quests","action":"quest_board"})
}

fn evidence(quest: i64) -> Value {
    json!({"type":"quests","action":"quest_evidence","quest_id":quest})
}

fn report(quest: i64, attempt: i64, report: Value) -> Value {
    json!({
        "type":"quests","action":"quest_report",
        "quest_id":quest,"attempt_id":attempt,"report":report
    })
}

fn settle(item: i64, verdict: &str) -> Value {
    json!({"kind":"settle_item","item_id":item,"verdict":verdict})
}

async fn ask(house: &HouseBackend, request: &ClientEnvelope) -> Result<Reply> {
    match house.execute(request).await? {
        ServerResponse::Quests(reply) => Ok(reply),
        other => bail!("expected a quest reply, got {other:?}"),
    }
}

async fn filed(house: &HouseBackend, request: &ClientEnvelope) -> Result<ReportOutcome> {
    match ask(house, request).await? {
        Reply::QuestReport { outcome, .. } => Ok(outcome),
        other => bail!("expected a report outcome, got {other:?}"),
    }
}

async fn refused(house: &HouseBackend, request: &ClientEnvelope) -> (FailureClass, String) {
    let failure = house.execute(request).await.unwrap_err();
    (failure.class(), failure.code().to_owned())
}

async fn claim(house: &HouseBackend, room: &str, quest: i64) -> Result<i64> {
    let request = frame(
        room,
        json!({"type":"docket","action":"claim","quest_id":quest}),
    )?;
    let ServerResponse::Docket {
        attempt_id: Some(attempt),
        ..
    } = house.execute(&request).await?
    else {
        bail!("claim returned no attempt")
    };
    Ok(attempt)
}

#[sqlx::test(migrations = false)]
async fn a_report_is_leased_then_reviewed_by_another_room(pool: PgPool) -> Result<()> {
    let Board {
        east,
        west,
        quest,
        items,
    } = setup(&pool).await?;
    offer(&pool, quest).await?;
    let attempt = claim(&west, "west", quest).await?;

    let progress = frame(
        "west",
        report(quest, attempt, json!({"kind":"progress","body":"Wick cut"})),
    )?;
    let receipt = filed(&west, &progress).await?;
    let ReportOutcome::Progress { progress_id } = receipt else {
        bail!("expected progress, got {receipt:?}")
    };
    assert_eq!(filed(&west, &progress).await?, receipt);

    // A reopened room is another session: it cannot use the first one's lease.
    let reopened = open(&pool, "west").await?;
    let foreign = frame(
        "west",
        report(quest, attempt, json!({"kind":"progress","body":"Mine now"})),
    )?;
    assert_eq!(
        refused(&reopened, &foreign).await,
        (FailureClass::PreconditionFailed, "stale_lease".into())
    );

    let submit = frame(
        "west",
        report(
            quest,
            attempt,
            json!({"kind":"submit","summary":"Lamp lit"}),
        ),
    )?;
    assert_eq!(filed(&west, &submit).await?, ReportOutcome::Submitted {});
    assert_eq!(filed(&west, &submit).await?, ReportOutcome::Submitted {});

    let own = frame("west", report(quest, attempt, settle(items[0], "met")))?;
    assert_eq!(refused(&west, &own).await.0, FailureClass::Forbidden);

    let met = frame("east", report(quest, attempt, settle(items[0], "met")))?;
    assert_eq!(
        filed(&east, &met).await?,
        ReportOutcome::Reviewed {
            state: QuestState::Submitted,
            successor_id: None
        }
    );
    let rejected = frame("east", report(quest, attempt, settle(items[1], "rejected")))?;
    assert_eq!(
        filed(&east, &rejected).await?,
        ReportOutcome::Reviewed {
            state: QuestState::Refused,
            successor_id: None
        }
    );

    let full = ask(&east, &frame("east", evidence(quest))?).await?;
    let Reply::QuestEvidence {
        quest: entry,
        attempts,
        items: verdicts,
        progress,
        events,
    } = &full
    else {
        bail!("expected evidence")
    };
    assert_eq!(entry.slug, IMPORTED_SLUG);
    assert_eq!((entry.acceptance.met, entry.acceptance.rejected), (1, 1));
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].attempt_id, attempt);
    assert_eq!(attempts[0].summary.as_deref(), Some("Lamp lit"));
    assert_eq!(attempts[0].state, AttemptState::Settled);
    assert_eq!(
        verdicts.iter().map(|item| item.verdict).collect::<Vec<_>>(),
        [
            Some(AcceptanceVerdict::Met),
            Some(AcceptanceVerdict::Rejected)
        ]
    );
    assert_eq!(progress.len(), 1);
    assert_eq!(progress[0].progress_id, progress_id);
    assert_eq!(progress[0].body, "Wick cut");
    assert_eq!(
        events.last().map(|event| event.state),
        Some(QuestState::Refused)
    );

    // Advancing one evidence list must leave the other three intact.
    for (cursor, list, id) in [
        ("after_attempt", "attempts", attempt),
        ("after_item", "items", items[0]),
        ("after_progress", "progress", progress_id),
        ("after_event", "events", events[0].event_id),
    ] {
        let mut next = evidence(quest);
        next[cursor] = json!(id);
        let mut expected = serde_json::to_value(&full)?;
        expected[list].as_array_mut().unwrap().remove(0);
        let page = ask(&east, &frame("east", next)?).await?;
        assert_eq!(serde_json::to_value(page)?, expected, "{cursor}");
    }

    let recorded: Vec<(String, String)> =
        sqlx::query_as("SELECT machine,to_state FROM insula_transitions ORDER BY id")
            .fetch_all(&pool)
            .await?;
    let recorded: Vec<_> = recorded
        .iter()
        .map(|(machine, state)| (machine.as_str(), state.as_str()))
        .collect();
    assert_eq!(
        recorded,
        [
            ("docket_quest", "claimed"),
            ("docket_quest", "submitted"),
            ("docket_quest", "refused"),
            ("docket_attempt", "settled"),
        ]
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn board_pages_honor_manual_limits(pool: PgPool) -> Result<()> {
    let Board { east, .. } = setup(&pool).await?;
    sqlx::query(
        "INSERT INTO docket_quests(goal_id,slug,title)
        SELECT goal_id,'lamp-'||i,'Lamp' FROM docket_goals CROSS JOIN generate_series(1,101) i",
    )
    .execute(&pool)
    .await?;
    for (limit, count) in [(None, 100), (Some(101), 101)] {
        let query = json!({"type":"quests","action":"quest_board","states":[],"limit":limit});
        let Reply::QuestBoard { quests } = ask(&east, &frame("east", query)?).await? else {
            bail!("missing board")
        };
        assert_eq!(quests.len(), count);
    }
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn the_board_lists_open_work_and_hides_foreign_drafts(pool: PgPool) -> Result<()> {
    let Board {
        east, west, quest, ..
    } = setup(&pool).await?;
    let every = json!({"type":"quests","action":"quest_board","states":[]});
    let (second, _) = draft(&pool, "second-lamp").await?;
    offer(&pool, second).await?;

    let Reply::QuestBoard { quests } = ask(&east, &frame("east", board())?).await? else {
        bail!("expected a board")
    };
    assert_eq!(quests.len(), 1);
    assert_eq!(
        (quests[0].quest_id, quests[0].state),
        (second, QuestState::Offered)
    );
    let Reply::QuestBoard { quests } = ask(&east, &frame("east", every.clone())?).await? else {
        bail!("expected a board")
    };
    assert_eq!(
        (quests[0].quest_id, quests[0].state),
        (quest, QuestState::Draft)
    );
    let Reply::QuestBoard { quests } = ask(&west, &frame("west", every)?).await? else {
        bail!("expected a board")
    };
    assert_eq!(quests.len(), 1, "only the owner sees a draft");
    assert_eq!(quests[0].quest_id, second);
    assert_eq!(
        refused(&west, &frame("west", evidence(quest))?).await.0,
        FailureClass::NotFound
    );

    offer(&pool, quest).await?;
    let attempt = claim(&west, "west", quest).await?;
    let other = claim(&east, "east", second).await?;
    let mut first = board();
    first["limit"] = json!(1);
    let Reply::QuestBoard { quests } = ask(&east, &frame("east", first)?).await? else {
        bail!("expected a board")
    };
    assert_eq!(quests.len(), 1);
    assert_eq!(quests[0].quest_id, quest);
    assert_eq!(quests[0].acceptance.pending, 2);
    let holder = quests[0].attempt.as_ref();
    assert_eq!(holder.map(|h| h.attempt_id), Some(attempt));
    assert_eq!(holder.map(|h| h.room.as_str()), Some("west"));

    let mut next = board();
    next["after"] = json!(quests[0].quest_id);
    let Reply::QuestBoard { quests } = ask(&east, &frame("east", next)?).await? else {
        bail!("expected a board")
    };
    assert_eq!(quests.len(), 1);
    assert_eq!(quests[0].quest_id, second);

    for (id, own, foreign) in [(quest, attempt, other), (second, other, attempt)] {
        let lookup = |attempt| {
            let mut query = evidence(id);
            query["attempt_id"] = json!(attempt);
            frame("east", query)
        };
        let Reply::QuestEvidence { quest, .. } = ask(&east, &lookup(own)?).await? else {
            bail!("expected evidence");
        };
        assert_eq!(quest.quest_id, id);
        assert_eq!(quest.attempt.as_ref().map(|a| a.attempt_id), Some(own));
        let missing = refused(&east, &lookup(i64::MAX)?).await;
        assert_eq!(missing.0, FailureClass::NotFound);
        assert_eq!(refused(&east, &lookup(foreign)?).await, missing);
    }
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn every_quest_door_refuses_a_wrong_operator_and_a_retired_room(pool: PgPool) -> Result<()> {
    let Board {
        east, west, quest, ..
    } = setup(&pool).await?;
    offer(&pool, quest).await?;
    let attempt = claim(&west, "west", quest).await?;
    // West must otherwise be eligible to review: use a different claimant.
    let (review, items) = draft(&pool, "review-lamp").await?;
    offer(&pool, review).await?;
    let submission = claim(&east, "east", review).await?;
    let submit = report(review, submission, json!({"kind":"submit","summary":"Lit"}));
    assert_eq!(
        filed(&east, &frame("east", submit)?).await?,
        ReportOutcome::Submitted {}
    );
    let requests = [
        board(),
        evidence(quest),
        report(quest, attempt, json!({"kind":"progress","body":"Late"})),
        report(quest, attempt, json!({"kind":"submit","summary":"Late"})),
        report(review, submission, settle(items[0], "met")),
    ]
    .map(|command| frame("west", command));

    let stranger = HouseBackend::Postgres(house(&pool, "west", "other")?);
    for request in &requests {
        let request = request
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        assert_eq!(refused(&stranger, request).await.0, FailureClass::Forbidden);
    }

    sqlx::query("UPDATE spirits SET status='retired',retired_at=now() WHERE room='west'")
        .execute(&pool)
        .await?;
    for request in &requests {
        let request = request
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        assert_eq!(refused(&west, request).await.0, FailureClass::Forbidden);
    }

    let (state, filed, verdicts): (String, i64, i64) = sqlx::query_as(
        "SELECT state,(SELECT count(*) FROM docket_progress),(SELECT count(*) FROM docket_verdicts)
         FROM docket_quests WHERE quest_id=$1",
    )
    .bind(quest)
    .fetch_one(&pool)
    .await?;
    assert_eq!((state.as_str(), filed, verdicts), ("claimed", 0, 0));
    Ok(())
}
