use docket::{Actor, Claim, Docket, Error, Page, Receipt, Request, install, provision_capability};
use hearth::machines::docket::{AcceptanceVerdict, AttemptState, GoalEvent, QuestState};
use hearth_ids::{NonEmptyText, PositiveId, RoomKey, Sha256Hex, Slug};
use protocol::commands::planes::DocketAction;
use sqlx::PgPool;

fn id(raw: i64) -> PositiveId {
    PositiveId::parse(raw).unwrap()
}

fn after(id: PositiveId) -> Page {
    Page {
        after: Some(id),
        ..Page::default()
    }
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
    let retry = NonEmptyText::parse(name).unwrap();
    let mut req = owner.request();
    req.retry_key = &retry;
    let Receipt::Posted(quest) = docket.execute(&req, &action).await.unwrap() else {
        panic!("expected post")
    };
    assert!(
        matches!(docket.execute(&req,&action).await.unwrap(), Receipt::Posted(replay) if replay == quest)
    );
    id(quest)
}

#[sqlx::test(migrations = false)]
async fn restricted_quest_requires_an_independent_visible_reviewer(pool: PgPool) {
    setup(&pool).await;
    let owner = seat(&pool, "owner").await;
    let worker = seat(&pool, "worker").await;
    let outsider = seat(&pool, "outsider").await;
    let docket = Docket::new(&pool);
    let actor = owner.request().actor;
    let slug = Slug::parse("goal").unwrap();
    let title = NonEmptyText::parse("Restricted").unwrap();
    let goal = id(docket
        .draft_goal(&actor, &slug, &title, true)
        .await
        .unwrap());
    assert_eq!(
        docket
            .draft_goal(&actor, &slug, &title, true)
            .await
            .unwrap(),
        goal.get()
    );
    assert!(matches!(
        docket.draft_goal(&actor, &slug, &title, false).await,
        Err(Error::Conflict)
    ));
    let quest = post(&docket, &owner, goal, "restricted").await;
    let criteria = [NonEmptyText::parse("Evidence").unwrap()];
    assert!(matches!(
        docket.offer(&actor, quest, &criteria).await,
        Err(Error::InvalidTransition)
    ));
    assert!(matches!(
        docket
            .transition_goal(&worker.request().actor, goal, GoalEvent::Activate)
            .await,
        Err(Error::Unauthorized)
    ));
    docket
        .transition_goal(&actor, goal, GoalEvent::Activate)
        .await
        .unwrap();

    assert!(matches!(
        docket
            .target_draft(&worker.request().actor, quest, Some(&worker.room))
            .await,
        Err(Error::Unauthorized)
    ));
    docket
        .target_draft(&actor, quest, Some(&owner.room))
        .await
        .unwrap();
    assert!(matches!(
        docket.offer(&actor, quest, &criteria).await,
        Err(Error::Unauthorized)
    ));
    docket.target_draft(&actor, quest, None).await.unwrap();
    assert!(
        docket
            .board(&owner.room, &[], Page::default())
            .await
            .unwrap()[0]
            .room
            .is_none()
    );
    docket
        .target_draft(&actor, quest, Some(&worker.room))
        .await
        .unwrap();
    assert!(
        docket
            .board(&worker.room, &[], Page::default())
            .await
            .unwrap()
            .is_empty()
    );

    let (_, items) = docket.offer(&actor, quest, &criteria).await.unwrap();
    assert!(matches!(
        docket.target_draft(&actor, quest, None).await,
        Err(Error::InvalidTransition)
    ));
    assert_eq!(
        docket
            .board(&worker.room, &[], Page::default())
            .await
            .unwrap()[0]
            .room
            .as_ref(),
        Some(&worker.room)
    );
    assert!(
        docket
            .board(&outsider.room, &[], Page::default())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        sqlx::query("INSERT INTO docket_items (quest_id,criterion) VALUES ($1,'late')")
            .bind(quest.get())
            .execute(&pool)
            .await
            .is_err()
    );

    let mut outsider_req = outsider.request();
    let claim_action = DocketAction::Claim { quest_id: quest };
    assert!(matches!(
        docket.execute(&outsider_req, &claim_action).await,
        Err(Error::Unauthorized)
    ));
    let mut req = worker.request();
    let first = claim(&docket, &req, quest).await;
    assert!(matches!(
        docket.expire_lease(&actor, quest).await,
        Err(Error::Conflict)
    ));
    sqlx::query("UPDATE docket_attempts SET lease_until=clock_timestamp() WHERE attempt_id=$1")
        .bind(first.attempt_id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        docket.expire_lease(&actor, quest).await.unwrap().to,
        "offered"
    );
    let key = NonEmptyText::parse("second").unwrap();
    req.retry_key = &key;
    let next = claim(&docket, &req, quest).await;
    let attempt = id(next.attempt_id);
    req.lease_token = next.lease_token();
    let submit = DocketAction::Submit {
        quest_id: quest,
        attempt_id: attempt,
        summary: NonEmptyText::parse("private").unwrap(),
    };
    docket.execute(&req, &submit).await.unwrap();

    assert!(
        docket
            .attempts(&outsider.room, quest, Page::default())
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        docket
            .attempts(&owner.room, quest, Page::default())
            .await
            .unwrap()[1]
            .summary
            .as_deref(),
        Some("private")
    );
    outsider_req.review_attempt = Some(attempt);
    let verdict = DocketAction::SettleItem {
        quest_id: quest,
        item_id: id(items[0]),
        verdict: AcceptanceVerdict::NotApplicable,
    };
    assert!(matches!(
        docket.execute(&outsider_req, &verdict).await,
        Err(Error::Unauthorized)
    ));
    assert!(sqlx::query("INSERT INTO docket_verdicts (attempt_id,item_id,reviewer,verdict) VALUES ($1,$2,'worker','met')").bind(next.attempt_id).bind(items[0]).execute(&pool).await.is_err());

    docket
        .transition_goal(&actor, goal, GoalEvent::Archive)
        .await
        .unwrap();
    assert_eq!(
        docket
            .transition_goal(&actor, goal, GoalEvent::Archive)
            .await
            .unwrap()
            .from,
        "active"
    );
    let mut review = owner.request();
    review.review_attempt = Some(attempt);
    assert!(
        matches!(docket.execute(&review,&verdict).await.unwrap(),Receipt::Reviewed {transition:Some(t),successor:None} if t.to=="settled")
    );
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
    let (_, replayed) = docket
        .offer(&owner.request().actor, quest, &criteria)
        .await
        .unwrap();
    assert_eq!(replayed, items);
    assert!(matches!(
        docket
            .offer(&owner.request().actor, quest, &criteria[..1])
            .await,
        Err(Error::Conflict)
    ));
    let policy = "89344cdffdcd74eef0cb2130a8deb71e43011e63d1b7e1a37a4173a5166d1148";
    assert_eq!(
        docket
            .board(&guest.room, &[], Page::default())
            .await
            .unwrap()[0]
            .acceptance_digest
            .as_ref()
            .map(Sha256Hex::as_str),
        Some(policy)
    );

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
    let wrong = Sha256Hex::parse("0".repeat(64)).unwrap();
    let mut impostor = worker.request();
    impostor.lease_token = Some(&wrong);
    assert!(matches!(
        docket.progress(&impostor, quest, attempt_id, &body).await,
        Err(Error::StaleLease)
    ));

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
        .progress_evidence(&owner.room, quest, Page::default())
        .await
        .unwrap();
    assert_eq!(evidence[0].body, body.as_str());
    let digest = "cc7dc011458d17f6a6ff619b8819f56ca6f4964a989489bd61623f46db22aa3f";
    assert_eq!(evidence[0].body_digest.as_str(), digest);
    assert_eq!(
        docket
            .progress(&leased, quest, attempt_id, &body)
            .await
            .unwrap(),
        progress_id
    );
    assert!(matches!(
        docket
            .progress(
                &leased,
                quest,
                attempt_id,
                &NonEmptyText::parse("different").unwrap()
            )
            .await,
        Err(Error::Conflict)
    ));
    assert_eq!(
        docket
            .board(&guest.room, &[], Page::default())
            .await
            .unwrap()[0]
            .state,
        QuestState::Claimed
    );
    assert!(
        docket
            .board(&guest.room, &[], after(quest))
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
    assert!(
        matches!(docket.execute(&reporter,&submit).await.unwrap(), Receipt::Submitted(t) if t.from=="claimed")
    );
    let changed = DocketAction::Submit {
        quest_id: quest,
        attempt_id: id(reclaimed.attempt_id),
        summary: NonEmptyText::parse("Different").unwrap(),
    };
    assert!(matches!(
        docket.execute(&reporter, &changed).await,
        Err(Error::Conflict)
    ));
    assert!(matches!(
        docket
            .progress(&reporter, quest, id(reclaimed.attempt_id), &body)
            .await,
        Err(Error::StaleLease)
    ));
    assert!(
        sqlx::query("UPDATE docket_attempts SET summary='overwritten' WHERE attempt_id=$1")
            .bind(reclaimed.attempt_id)
            .execute(&pool)
            .await
            .is_err()
    );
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
    assert_eq!(
        docket
            .reoffer(&owner.request().actor, quest)
            .await
            .unwrap()
            .from,
        "refused"
    );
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
    assert!(
        matches!(docket.execute(&review,&met(item2)).await.unwrap(), Receipt::Reviewed {transition:Some(t),successor:Some(next)} if next==successor && t.to=="settled")
    );
    assert!(matches!(
        docket.execute(&review, &met(item)).await.unwrap(),
        Receipt::Reviewed {
            transition: None,
            successor: None
        }
    ));
    let events = docket
        .events(&worker.room, id(successor), Page::default())
        .await
        .unwrap();
    assert_eq!(
        events
            .iter()
            .map(|e| (e.previous_state, e.state))
            .collect::<Vec<_>>(),
        [
            (None, QuestState::Draft),
            (Some(QuestState::Draft), QuestState::Offered)
        ]
    );
    assert_eq!(
        docket.board(&worker.room, &[], after(quest)).await.unwrap()[0]
            .acceptance_digest
            .as_ref()
            .map(Sha256Hex::as_str),
        Some(policy)
    );
    let successor_row: (String,i64) = sqlx::query_as("SELECT state,(SELECT count(*) FROM docket_items WHERE quest_id=$1) FROM docket_quests WHERE quest_id=$1 AND predecessor_id=$2")
        .bind(successor).bind(quest.get()).fetch_one(&pool).await.unwrap();
    assert_eq!(successor_row, ("offered".into(), 2));
    let history = docket
        .attempts(&owner.room, quest, Page::default())
        .await
        .unwrap();
    assert_eq!(history[0].state, AttemptState::Reclaimed);
    assert_eq!(history[1].summary.as_deref(), Some("Actual evidence"));
    assert_eq!(
        history[1].summary_digest.as_ref().map(Sha256Hex::as_str),
        Some(digest)
    );
    let verdicts = docket
        .items(
            &worker.room,
            quest,
            Some(reclaimed.attempt_id),
            Page::default(),
        )
        .await
        .unwrap();
    assert_eq!(verdicts[0].verdict, Some(AcceptanceVerdict::Rejected));
    assert_eq!(verdicts[0].reviewer.as_ref(), Some(&owner.room));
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
    assert_eq!(
        docket
            .yield_lease(&leased, quest, id(first.attempt_id))
            .await
            .unwrap()
            .to,
        "offered"
    );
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
    assert!(
        matches!(docket.execute(&owner.request(),&abandon).await.unwrap(),Receipt::Abandoned(t) if t.from=="claimed")
    );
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
