use docket::{Actor, Claim, Docket, Error, Receipt, Request, install, provision_capability};
use hearth::machines::docket::{AcceptanceVerdict, GoalEvent};
use hearth_ids::{NonEmptyText, PositiveId, RoomKey, Sha256Hex, Slug};
use protocol::commands::planes::DocketAction;
use sqlx::PgPool;

fn id(raw: i64) -> PositiveId {
    PositiveId::parse(raw).unwrap()
}

struct Seat {
    room: RoomKey,
    session: NonEmptyText<256>,
    capability: NonEmptyText<256>,
    retry: NonEmptyText<256>,
}

impl Seat {
    fn request(&self) -> Request<'_> {
        Request {
            actor: Actor {
                room: &self.room,
                session: &self.session,
                capability: &self.capability,
            },
            retry_key: &self.retry,
            lease_token: None,
            review_attempt: None,
        }
    }
}

async fn seat(pool: &PgPool, name: &str) -> Seat {
    let capability = NonEmptyText::parse(format!("credential for {name}")).unwrap();
    let digest: String = sqlx::query_scalar("SELECT encode(digest($1,'sha256'),'hex')")
        .bind(capability.as_str())
        .fetch_one(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO spirits (room, spirit_name, operator_key) VALUES ($1,$1,'demo')")
        .bind(name)
        .execute(pool)
        .await
        .unwrap();
    let room = RoomKey::parse(name).unwrap();
    provision_capability(pool, &room, &Sha256Hex::parse(digest).unwrap())
        .await
        .unwrap();
    Seat {
        room,
        capability,
        session: NonEmptyText::parse("session").unwrap(),
        retry: NonEmptyText::parse("request").unwrap(),
    }
}

async fn setup(pool: &PgPool) {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await
        .unwrap();
    install(pool).await.unwrap();
    install(pool).await.unwrap();
    sqlx::query("INSERT INTO operators (operator_key,display_name) VALUES ('demo','Demo')")
        .execute(pool)
        .await
        .unwrap();
}

async fn claim(docket: &Docket<'_>, req: &Request<'_>, quest_id: PositiveId) -> Claim {
    let Receipt::Claimed(claim) = docket
        .execute(req, &DocketAction::Claim { quest_id })
        .await
        .unwrap()
    else {
        panic!("expected claim")
    };
    claim
}

async fn post(docket: &Docket<'_>, owner: &Seat, goal_id: PositiveId, name: &str) -> PositiveId {
    let action = DocketAction::PostQuest {
        goal_id,
        slug: Slug::parse(name).unwrap(),
        title: NonEmptyText::parse("worker's result").unwrap(),
    };
    let Receipt::Posted(quest) = docket.execute(&owner.request(), &action).await.unwrap() else {
        panic!("expected post")
    };
    assert!(
        matches!(docket.execute(&owner.request(),&action).await.unwrap(), Receipt::Posted(replay) if replay == quest)
    );
    id(quest)
}

#[sqlx::test(migrations = false)]
async fn fenced_attempts_and_review_survive_reoffer(pool: PgPool) {
    setup(&pool).await;
    let owner = seat(&pool, "owner").await;
    let mut worker = seat(&pool, "worker").await;
    let guest = seat(&pool, "guest").await;
    let docket = Docket::new(&pool);
    let goal = id(docket
        .draft_goal(
            &owner.request().actor,
            &Slug::parse("goal").unwrap(),
            &NonEmptyText::parse("Goal").unwrap(),
            true,
        )
        .await
        .unwrap());
    docket
        .transition_goal(&owner.request().actor, goal, GoalEvent::Activate)
        .await
        .unwrap();
    let quest = post(&docket, &owner, goal, "quest").await;
    let criteria = [
        NonEmptyText::parse("Check bytes").unwrap(),
        NonEmptyText::parse("Check rows").unwrap(),
    ];
    let (_, items) = docket
        .offer(&owner.request().actor, quest, &criteria)
        .await
        .unwrap();
    let item = id(items[0]);
    let item2 = id(items[1]);
    let mut forged = worker.request();
    forged.actor.capability = &guest.capability;
    assert!(matches!(
        docket
            .execute(&forged, &DocketAction::Claim { quest_id: quest })
            .await,
        Err(Error::Unauthorized)
    ));
    let first = claim(&docket, &worker.request(), quest).await;
    let replay = claim(&docket, &worker.request(), quest).await;
    assert_eq!(replay.attempt_id, first.attempt_id);
    assert!(replay.lease_token().is_none());
    let body = NonEmptyText::parse("Actual evidence").unwrap();
    let mut leased = worker.request();
    leased.lease_token = first.lease_token();
    let attempt_id = id(first.attempt_id);
    let mut stolen = guest.request();
    stolen.lease_token = first.lease_token();
    assert!(matches!(
        docket.progress(&stolen, quest, attempt_id, &body).await,
        Err(Error::StaleLease)
    ));
    let mut sibling = worker.request();
    sibling.lease_token = first.lease_token();
    sibling.actor.session = &guest.capability;
    assert!(matches!(
        docket.progress(&sibling, quest, attempt_id, &body).await,
        Err(Error::StaleLease)
    ));
    let progress_id = docket
        .progress(&leased, quest, attempt_id, &body)
        .await
        .unwrap();
    let persisted: String =
        sqlx::query_scalar("SELECT body FROM docket_progress WHERE progress_id=$1")
            .bind(progress_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(persisted, body.as_str());
    let evidence = docket
        .progress_evidence(&owner.room, attempt_id, None)
        .await
        .unwrap();
    assert_eq!(evidence[0].body, body.as_str());
    assert_eq!(
        docket.board(&guest.room, None).await.unwrap()[0].state,
        "claimed"
    );
    assert!(
        docket
            .board(&guest.room, Some(quest))
            .await
            .unwrap()
            .is_empty()
    );
    sqlx::query("UPDATE docket_attempts SET lease_until=clock_timestamp()-interval '1 second' WHERE attempt_id=$1")
        .bind(first.attempt_id).execute(&pool).await.unwrap();
    assert!(matches!(
        docket.progress(&leased, quest, attempt_id, &body).await,
        Err(Error::StaleLease)
    ));
    let reclaimed = claim(&docket, &guest.request(), quest).await;
    assert_eq!(reclaimed.epoch, first.epoch + 1);
    let mut reporter = guest.request();
    reporter.lease_token = reclaimed.lease_token();
    let submit = DocketAction::Submit {
        quest_id: quest,
        attempt_id: id(reclaimed.attempt_id),
        summary: body.clone(),
    };
    docket.execute(&reporter, &submit).await.unwrap();
    let reject = DocketAction::SettleItem {
        quest_id: quest,
        item_id: item,
        verdict: AcceptanceVerdict::Rejected,
    };
    reporter.review_attempt = Some(id(reclaimed.attempt_id));
    assert!(matches!(
        docket.execute(&reporter, &reject).await,
        Err(Error::Unauthorized)
    ));
    let mut review = owner.request();
    review.review_attempt = reporter.review_attempt;
    assert!(
        matches!(docket.execute(&review,&reject).await.unwrap(),Receipt::Reviewed { transition:Some(t), successor:None } if t.to=="refused")
    );
    docket.reoffer(&owner.request().actor, quest).await.unwrap();
    worker.retry = NonEmptyText::parse("retry after refusal").unwrap();
    let fresh = claim(&docket, &worker.request(), quest).await;
    let mut reporter = worker.request();
    reporter.lease_token = fresh.lease_token();
    docket
        .execute(
            &reporter,
            &DocketAction::Submit {
                quest_id: quest,
                attempt_id: id(fresh.attempt_id),
                summary: body,
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        docket.execute(&review, &reject).await,
        Err(Error::Conflict)
    ));
    review.review_attempt = Some(id(fresh.attempt_id));
    let met = |item_id| DocketAction::SettleItem {
        quest_id: quest,
        item_id,
        verdict: AcceptanceVerdict::Met,
    };
    assert!(matches!(
        docket.execute(&review, &met(item)).await.unwrap(),
        Receipt::Reviewed {
            transition: None,
            successor: None
        }
    ));
    let Receipt::Reviewed {
        transition: Some(t),
        successor: Some(successor),
    } = docket.execute(&review, &met(item2)).await.unwrap()
    else {
        panic!("expected rearmer")
    };
    assert_eq!(t.to, "settled");
    let successor_row: (String,i64) = sqlx::query_as("SELECT state,(SELECT count(*) FROM docket_items WHERE quest_id=$1) FROM docket_quests WHERE quest_id=$1 AND predecessor_id=$2")
        .bind(successor).bind(quest.get()).fetch_one(&pool).await.unwrap();
    assert_eq!(successor_row, ("offered".into(), 2));
    let history = docket.attempts(&owner.room, quest, None).await.unwrap();
    assert_eq!(history[0].state, "reclaimed");
    assert_eq!(history[1].summary.as_deref(), Some("Actual evidence"));
    let verdicts = docket
        .items(&worker.room, quest, Some(id(reclaimed.attempt_id)), None)
        .await
        .unwrap();
    assert_eq!(verdicts[0].verdict.as_deref(), Some("rejected"));
    assert_eq!(verdicts[0].reviewer.as_deref(), Some("owner"));
    assert!(verdicts[1].verdict.is_none());
}

#[sqlx::test(migrations = false)]
async fn completed_goal_blocks_rearm_and_abandon_retires_lease(pool: PgPool) {
    setup(&pool).await;
    let owner = seat(&pool, "owner").await;
    let worker = seat(&pool, "worker").await;
    let docket = Docket::new(&pool);
    let goal = id(docket
        .draft_goal(
            &owner.request().actor,
            &Slug::parse("goal").unwrap(),
            &NonEmptyText::parse("Goal").unwrap(),
            true,
        )
        .await
        .unwrap());
    docket
        .transition_goal(&owner.request().actor, goal, GoalEvent::Activate)
        .await
        .unwrap();
    let quest = post(&docket, &owner, goal, "main").await;
    let (_, items) = docket
        .offer(
            &owner.request().actor,
            quest,
            &[NonEmptyText::parse("Check proof").unwrap()],
        )
        .await
        .unwrap();
    let first = claim(&docket, &worker.request(), quest).await;
    let mut leased = worker.request();
    leased.lease_token = first.lease_token();
    docket
        .yield_lease(&leased, quest, id(first.attempt_id))
        .await
        .unwrap();
    let second_retry = NonEmptyText::parse("second claim").unwrap();
    leased.retry_key = &second_retry;
    let second = claim(&docket, &leased, quest).await;
    leased.lease_token = second.lease_token();
    docket
        .execute(
            &leased,
            &DocketAction::Submit {
                quest_id: quest,
                attempt_id: id(second.attempt_id),
                summary: NonEmptyText::parse("Ready").unwrap(),
            },
        )
        .await
        .unwrap();
    let other = post(&docket, &owner, goal, "other").await;
    docket
        .offer(
            &owner.request().actor,
            other,
            &[NonEmptyText::parse("Check other proof").unwrap()],
        )
        .await
        .unwrap();
    let active = claim(&docket, &worker.request(), other).await;
    let abandon = DocketAction::Abandon {
        quest_id: other,
        reason: NonEmptyText::parse("No longer needed").unwrap(),
    };
    assert!(matches!(
        docket.execute(&worker.request(), &abandon).await,
        Err(Error::Unauthorized)
    ));
    docket.execute(&owner.request(), &abandon).await.unwrap();
    let attempt_state: String =
        sqlx::query_scalar("SELECT state FROM docket_attempts WHERE attempt_id=$1")
            .bind(active.attempt_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(attempt_state, "yielded");
    docket
        .transition_goal(&owner.request().actor, goal, GoalEvent::Complete)
        .await
        .unwrap();
    let mut review = owner.request();
    review.review_attempt = Some(id(second.attempt_id));
    assert!(
        matches!(docket.execute(&review,&DocketAction::SettleItem { quest_id:quest, item_id:id(items[0]), verdict:AcceptanceVerdict::Met }).await.unwrap(),Receipt::Reviewed { transition:Some(t),successor:None } if t.to=="settled")
    );
}
