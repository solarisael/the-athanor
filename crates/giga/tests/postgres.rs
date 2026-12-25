use giga::{
    CandidateDraft, Capture, Classifier, ClassifierFailure, Error, MemoryWriter, Promotion,
    PromotionReceipt, RecallReader, RoomWorker, RunOutcome, Scope, Settlement, Source, SourceRole,
    Store,
};
use hearth::machines::giga::{
    GigaQueueState as Queue, GigaReviewEvent as Event, GigaReviewState as Review,
    GigaWorkerEvent as Worker,
};
use hearth_ids::{NonEmptyText, OperatorKey, PositiveId, RoomKey, Sha256Hex, Slug};
use protocol::commands::{memory::LessonWrite, planes::GigaReviewCommand};
use sqlx::{PgConnection, PgPool};
use std::num::NonZeroU16;

async fn setup(pool: &PgPool) -> (Store, RoomKey, RoomKey) {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await
        .unwrap();
    let store = Store::new(pool.clone());
    store.install().await.unwrap();
    store.install().await.unwrap();
    sqlx::raw_sql("INSERT INTO operators(operator_key, display_name) VALUES ('op', 'Operator');
        INSERT INTO spirits(room, spirit_name, operator_key) VALUES ('east', 'East', 'op'), ('west', 'West', 'op');")
        .execute(pool).await.unwrap();
    (
        store,
        RoomKey::parse("east").unwrap(),
        RoomKey::parse("west").unwrap(),
    )
}

fn capture(session: &str) -> Capture {
    Capture {
        session: NonEmptyText::parse(session).unwrap(),
        key: NonEmptyText::parse("window-1").unwrap(),
        sources: vec![Source {
            id: NonEmptyText::parse("turn-1").unwrap(),
            role: SourceRole::User,
            text: "abc".into(),
            sha256: Sha256Hex::parse(
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            )
            .unwrap(),
        }],
    }
}

fn draft(id: &str) -> CandidateDraft {
    CandidateDraft {
        summary: NonEmptyText::parse("Compare the two observations").unwrap(),
        proof_ids: vec![NonEmptyText::parse(id).unwrap()],
    }
}

#[sqlx::test(migrations = false)]
async fn capture_retries_are_scoped_and_stale_attempts_cannot_settle(pool: PgPool) {
    let (store, east, west) = setup(&pool).await;
    let normal = capture("parent");
    let id = store.capture(&east, &normal).await.unwrap();
    assert_eq!(store.capture(&east, &normal).await.unwrap(), id);
    let child = store.capture(&east, &capture("child")).await.unwrap();
    assert_ne!(child, id);
    let other = store.capture(&west, &normal).await.unwrap();
    assert!(matches!(
        store.event_status(&west, id).await,
        Err(Error::NotFound)
    ));
    let mut changed = capture("parent");
    changed.sources[0].role = SourceRole::Assistant;
    assert!(matches!(
        store.capture(&east, &changed).await,
        Err(Error::CaptureConflict)
    ));
    changed.sources[0].text = "tampered".into();
    assert!(matches!(
        store.capture(&east, &changed).await,
        Err(Error::InvalidInput)
    ));
    assert_eq!(
        store
            .maintain(Scope::Room(&east), &[id, child, other])
            .await
            .unwrap(),
        0
    );

    let mut lock = pool.begin().await.unwrap();
    sqlx::query("SELECT event_id FROM giga_events WHERE event_id = $1 FOR UPDATE")
        .bind(id)
        .execute(&mut *lock)
        .await
        .unwrap();
    let second = store.claim(&east).await.unwrap().lease.unwrap();
    assert_eq!(second.event_id(), child);
    assert_eq!(
        store
            .settle(&east, second, Settlement::Retry)
            .await
            .unwrap()
            .0,
        Queue::Pending
    );
    lock.rollback().await.unwrap();

    let old = store.claim(&east).await.unwrap().lease.unwrap();
    assert_eq!(old.event_id(), id);
    assert_eq!(store.maintain(Scope::Room(&east), &[id]).await.unwrap(), 0);
    sqlx::query("UPDATE giga_events SET lease_until = '-infinity' WHERE event_id = $1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let current = store.claim(&east).await.unwrap().lease.unwrap();
    assert_eq!(current.event_id(), id);
    assert_eq!(store.event_status(&east, id).await.unwrap().attempts, 2);
    assert!(matches!(
        store
            .settle(&east, old, Settlement::Complete(vec![draft("turn-1")]))
            .await,
        Err(Error::StaleLease)
    ));
    assert_eq!(
        store
            .settle(&east, current, Settlement::Complete(vec![]))
            .await
            .unwrap()
            .0,
        Queue::Done
    );
    let outcomes: Vec<String> = sqlx::query_scalar(
        "SELECT outcome FROM giga_event_attempts WHERE event_id=$1 ORDER BY attempt",
    )
    .bind(id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(outcomes, ["lease_expired", "succeeded"]);

    assert_eq!(
        store
            .maintain(Scope::Room(&east), &[id, child, other])
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        store.event_status(&west, other).await.unwrap().state,
        Queue::Pending
    );
}

#[sqlx::test(migrations = false)]
async fn abandoned_final_attempt_dead_letters_without_a_candidate(pool: PgPool) {
    let (store, east, _) = setup(&pool).await;
    let id = store.capture(&east, &capture("abandoned")).await.unwrap();
    let mut attempt = 1;
    loop {
        let lease = store.claim(&east).await.unwrap().lease.unwrap();
        assert_eq!(lease.event_id(), id);
        sqlx::query("UPDATE giga_events SET lease_until = '-infinity' WHERE event_id = $1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        assert!(matches!(
            store
                .settle(&east, lease, Settlement::Complete(vec![draft("turn-1")]))
                .await,
            Err(Error::StaleLease)
        ));
        if attempt == 5 {
            break;
        }
        attempt += 1;
    }
    assert!(store.claim(&east).await.unwrap().lease.is_none());
    let status = store.event_status(&east, id).await.unwrap();
    assert_eq!(status.state, Queue::DeadLetter);
    assert_eq!(status.attempts, attempt);
    assert!(
        store
            .candidates(Scope::Room(&east), None, None, NonZeroU16::MIN)
            .await
            .unwrap()
            .is_empty()
    );
}

#[sqlx::test(migrations = false)]
async fn a_purged_turn_cannot_be_reclassified(pool: PgPool) -> Result<(), Error> {
    let (store, room, _) = setup(&pool).await;
    let original = capture("one");
    let (first, retry) = tokio::join!(
        store.capture(&room, &original),
        store.capture(&room, &original)
    );
    let id = first?;
    assert_eq!(retry?, id);

    let lease = store.claim(&room).await?.lease.unwrap();
    store.install().await?;
    store
        .settle(&room, lease, Settlement::Complete(vec![]))
        .await?;
    assert_eq!(store.maintain(Scope::Room(&room), &[id]).await?, 1);
    assert_eq!(store.capture(&room, &original).await?, id);

    let mut changed = capture("one");
    changed.key = NonEmptyText::parse("another-key").unwrap();
    assert!(matches!(
        store.capture(&room, &changed).await,
        Err(Error::CaptureConflict)
    ));
    changed.sources[0].role = SourceRole::Assistant;
    assert!(matches!(
        store.capture(&room, &changed).await,
        Err(Error::CaptureConflict)
    ));
    assert!(store.claim(&room).await?.lease.is_none());

    let fresh = store.capture(&room, &capture("another-session")).await?;
    assert_eq!(store.claim(&room).await?.lease.unwrap().event_id(), fresh);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn expiry_during_candidate_insert_rolls_back_the_entire_settlement(
    pool: PgPool,
) -> Result<(), Error> {
    let (store, room, _) = setup(&pool).await;
    let id = store.capture(&room, &capture("expiring")).await?;
    let lease = store.claim(&room).await?.lease.unwrap();

    sqlx::raw_sql(
        "CREATE FUNCTION expire() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
             UPDATE giga_events SET lease_until = '-infinity' WHERE event_id = NEW.event_id;
             RETURN NEW;
         END $$;
         CREATE TRIGGER expire AFTER INSERT ON giga_candidates FOR EACH ROW EXECUTE FUNCTION expire();",
    ).execute(&pool).await?;

    let result = store
        .settle(&room, lease, Settlement::Complete(vec![draft("turn-1")]))
        .await;
    assert!(matches!(result, Err(Error::StaleLease)));
    assert_eq!(store.event_status(&room, id).await?.state, Queue::Leased);
    assert!(
        store
            .candidates(Scope::Room(&room), None, None, NonZeroU16::MIN)
            .await?
            .is_empty()
    );
    Ok(())
}

struct Comparison;
impl RecallReader for Comparison {
    async fn known_memory(
        &self,
        _: &RoomKey,
        _: i64,
    ) -> Result<Vec<NonEmptyText<1024>>, ClassifierFailure> {
        Ok(vec![NonEmptyText::parse("known-memory").unwrap()])
    }
}
struct Classify(&'static str);
impl Classifier for Classify {
    async fn classify(
        &self,
        sources: &[Source],
        known: &[NonEmptyText<1024>],
    ) -> Result<Vec<CandidateDraft>, ClassifierFailure> {
        assert_eq!(sources[0].text, "abc");
        assert_eq!(known[0].as_str(), "known-memory");
        Ok(vec![draft(self.0)])
    }
}

struct Writer {
    fail: bool,
}
impl MemoryWriter for Writer {
    async fn write_memory(
        &self,
        db: &mut PgConnection,
        room: &RoomKey,
        operator: &OperatorKey,
        title: &NonEmptyText<240>,
        body: &NonEmptyText<65536>,
    ) -> Result<PositiveId, Error> {
        let id = sqlx::query_scalar(
            "INSERT INTO memories(room, title, body, operator_key) VALUES ($1, $2, $3, $4) RETURNING id",
        )
        .bind(room.as_str())
        .bind(title.as_str())
        .bind(body.as_str())
.bind(operator.as_str())
        .fetch_one(db)
        .await?;
        if self.fail {
            return Err(Error::InvalidInput);
        }
        Ok(PositiveId::parse(id).unwrap())
    }
    async fn write_lesson(
        &self,
        db: &mut PgConnection,
        room: &RoomKey,
        lesson: &LessonWrite,
    ) -> Result<PositiveId, Error> {
        let LessonWrite::Coding {
            slug, title, body, ..
        } = lesson
        else {
            return Err(Error::InvalidInput);
        };
        let id = sqlx::query_scalar("INSERT INTO lessons(family, scope, slug, title, body) VALUES ('coding', $1, $2, $3, $4) RETURNING id")
            .bind(room.as_str()).bind(slug.as_str()).bind(title.as_str()).bind(body.as_str()).fetch_one(db).await?;
        Ok(PositiveId::parse(id).unwrap())
    }
}

#[sqlx::test(migrations = false)]
async fn only_citable_sources_create_candidates_and_promotion_is_atomic(pool: PgPool) {
    let (store, east, west) = setup(&pool).await;
    let operator = OperatorKey::parse("op").unwrap();
    let mut worker = RoomWorker::new(east.clone(), std::time::Duration::from_secs(5));
    let event_id = store.capture(&east, &capture("first")).await.unwrap();
    assert!(matches!(
        worker
            .run_once(&store, &Comparison, &Classify("turn-1"))
            .await,
        Err(Error::InvalidState)
    ));
    worker.transition(Worker::Enable).unwrap();
    let outcome = worker
        .run_once(&store, &Comparison, &Classify("turn-1"))
        .await
        .unwrap();
    assert!(
        matches!(outcome,RunOutcome::Settled{event_id:id,state:Queue::Done,failure:None,transitions} if id==event_id && transitions[0].to=="leased" && transitions[1].to=="done")
    );
    let poisoned = store.capture(&east, &capture("second")).await.unwrap();
    let outcome = worker
        .run_once(&store, &Comparison, &Classify("known-memory"))
        .await
        .unwrap();
    assert!(
        matches!(outcome,RunOutcome::Settled{event_id:id,state:Queue::DeadLetter,failure:Some(ClassifierFailure::InvalidEvidence),transitions} if id==poisoned && transitions[1].to=="dead_letter")
    );
    worker.transition(Worker::BeginClose).unwrap();
    worker.transition(Worker::Closed).unwrap();
    assert_eq!(
        store
            .maintain(Scope::Room(&east), &[event_id, poisoned])
            .await
            .unwrap(),
        1
    );
    let limit = NonZeroU16::MIN;
    let row = store
        .candidates(Scope::Room(&east), None, None, limit)
        .await
        .unwrap()
        .pop()
        .unwrap();
    let id = PositiveId::parse(row.id).unwrap();
    assert_eq!(row.proof_ids, ["turn-1"]);
    assert_eq!(row.event_id, Some(event_id));
    assert!(
        store
            .candidates(Scope::Room(&west), None, None, limit)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        store
            .candidates(Scope::All, None, Some(id), limit)
            .await
            .unwrap()
            .is_empty()
    );
    let command = |event| GigaReviewCommand {
        candidate_id: id,
        event,
        note: Some(NonEmptyText::parse("reviewer's exact note").unwrap()),
    };
    assert!(matches!(
        store.review(&west, &command(Event::ParkCurio)).await,
        Err(Error::NotFound)
    ));
    assert!(matches!(
        store.review(&east, &command(Event::Promote)).await,
        Err(Error::PromotionRequired)
    ));
    let audit = store
        .review(&east, &command(Event::ParkCurio))
        .await
        .unwrap();
    let note: String = sqlx::query_scalar("SELECT note FROM giga_reviews WHERE review_id = $1")
        .bind(audit.audit_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(note, "reviewer's exact note");

    let memory = Promotion::Memory {
        title: NonEmptyText::parse("Observation").unwrap(),
        body: NonEmptyText::parse("A durable observation").unwrap(),
    };
    assert!(matches!(
        store
            .promote(&east, &operator, id, None, &memory, &Writer { fail: true })
            .await,
        Err(Error::InvalidInput)
    ));
    assert_eq!(
        store
            .candidates(Scope::All, None, None, limit)
            .await
            .unwrap()[0]
            .state,
        Review::Curio
    );
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM memories), (SELECT count(*) FROM giga_reviews)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(counts, (0, 1));
    sqlx::raw_sql("CREATE FUNCTION misroute() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN NEW.room = 'west'; RETURN NEW; END $$; CREATE TRIGGER misroute BEFORE INSERT ON memories FOR EACH ROW EXECUTE FUNCTION misroute();").execute(&pool).await.unwrap();
    assert!(matches!(
        store
            .promote(&east, &operator, id, None, &memory, &Writer { fail: false })
            .await,
        Err(Error::InvalidState)
    ));
    sqlx::query("DROP TRIGGER misroute ON memories")
        .execute(&pool)
        .await
        .unwrap();
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM memories),(SELECT count(*) FROM giga_reviews)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(counts, (0, 1));
    let (audit, receipt) = store
        .promote(&east, &operator, id, None, &memory, &Writer { fail: false })
        .await
        .unwrap();
    let target: i64 =
        sqlx::query_scalar("SELECT memory_id FROM giga_promotion_targets WHERE review_id = $1")
            .bind(audit.audit_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        receipt,
        PromotionReceipt::Memory(PositiveId::parse(target).unwrap())
    );
    assert!(matches!(
        store
            .promote(&east, &operator, id, None, &memory, &Writer { fail: false })
            .await,
        Err(Error::IllegalTransition { .. })
    ));

    store.capture(&west, &capture("third")).await.unwrap();
    let lease = store.claim(&west).await.unwrap().lease.unwrap();
    store
        .settle(&west, lease, Settlement::Complete(vec![draft("turn-1")]))
        .await
        .unwrap();
    let candidate = store
        .candidates(Scope::Room(&west), None, None, limit)
        .await
        .unwrap()
        .pop()
        .unwrap();
    let lesson = Promotion::Lesson(LessonWrite::Coding {
        slug: Slug::parse("observation").unwrap(),
        title: NonEmptyText::parse("Observation").unwrap(),
        body: NonEmptyText::parse("Lesson body").unwrap(),
        tags: vec![],
    });
    let (audit, receipt) = store
        .promote(
            &west,
            &operator,
            PositiveId::parse(candidate.id).unwrap(),
            None,
            &lesson,
            &Writer { fail: false },
        )
        .await
        .unwrap();
    let target: i64 =
        sqlx::query_scalar("SELECT lesson_id FROM giga_promotion_targets WHERE review_id = $1")
            .bind(audit.audit_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        receipt,
        PromotionReceipt::Lesson(PositiveId::parse(target).unwrap())
    );
}

#[sqlx::test(migrations = false)]
async fn direct_sql_cannot_rewrite_evidence_or_forge_review_authority(
    pool: PgPool,
) -> Result<(), Error> {
    let (store, room, _) = setup(&pool).await;
    store.capture(&room, &capture("private")).await?;
    let lease = store.claim(&room).await?.lease.unwrap();

    let refused = sqlx::query("UPDATE giga_events SET payload = '[]'")
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(
        refused.as_database_error().unwrap().code().as_deref(),
        Some("P0001")
    );
    store
        .settle(&room, lease, Settlement::Complete(vec![draft("turn-1")]))
        .await?;
    let id = sqlx::query_scalar::<_, i64>("SELECT candidate_id FROM giga_candidates")
        .fetch_one(&pool)
        .await?;

    let mut forged = pool.begin().await?;
    sqlx::query("SET LOCAL athanor.giga_review_internal = '1'")
        .execute(&mut *forged)
        .await?;
    let refused = sqlx::query(
        "INSERT INTO giga_reviews(candidate_id, from_state, to_state) VALUES ($1, 'pending', 'dismissed')",
    ).bind(id).execute(&mut *forged).await.unwrap_err();
    assert_eq!(
        refused.as_database_error().unwrap().code().as_deref(),
        Some("P0001")
    );
    forged.rollback().await?;

    for statement in [
        "UPDATE giga_candidates SET summary = 'invented'",
        "UPDATE giga_candidates SET proof_ids = ARRAY['another-turn']",
        "UPDATE giga_candidates SET review_state = 'promoted'",
        "INSERT INTO giga_candidates(room, event_id, summary, proof_ids)
         SELECT room, event_id, summary, proof_ids FROM giga_candidates",
    ] {
        let error = sqlx::query(statement).execute(&pool).await.unwrap_err();
        assert_eq!(
            error.as_database_error().unwrap().code().as_deref(),
            Some("P0001")
        );
    }

    let command = GigaReviewCommand {
        candidate_id: PositiveId::parse(id).unwrap(),
        event: Event::Dismiss,
        note: None,
    };
    store.review(&room, &command).await?;
    let states: Vec<String> = sqlx::query_scalar("SELECT to_state FROM giga_reviews")
        .fetch_all(&pool)
        .await?;
    assert_eq!(states, ["dismissed"]);
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn mismatched_destinations_roll_back_and_only_one_reviewer_can_promote(
    pool: PgPool,
) -> Result<(), Error> {
    let (store, room, _) = setup(&pool).await;
    let operator = OperatorKey::parse("op").unwrap();
    store.capture(&room, &capture("destination")).await?;
    let lease = store.claim(&room).await?.lease.unwrap();
    store
        .settle(&room, lease, Settlement::Complete(vec![draft("turn-1")]))
        .await?;
    let id = PositiveId::parse(
        sqlx::query_scalar("SELECT candidate_id FROM giga_candidates")
            .fetch_one(&pool)
            .await?,
    )
    .unwrap();
    let memory = Promotion::Memory {
        title: NonEmptyText::parse("Exact").unwrap(),
        body: NonEmptyText::parse("Approved").unwrap(),
    };
    let lesson = Promotion::Lesson(LessonWrite::Coding {
        slug: Slug::parse("exact").unwrap(),
        title: NonEmptyText::parse("Exact").unwrap(),
        body: NonEmptyText::parse("Approved").unwrap(),
        tags: vec![],
    });
    let writer = Writer { fail: false };

    sqlx::raw_sql(
        "CREATE FUNCTION substitute() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN NEW.body := 'Other text'; RETURN NEW; END $$;
         CREATE TRIGGER substitute BEFORE INSERT ON memories FOR EACH ROW EXECUTE FUNCTION substitute();
         CREATE TRIGGER substitute BEFORE INSERT ON lessons FOR EACH ROW EXECUTE FUNCTION substitute();",
    ).execute(&pool).await?;
    for request in [&lesson, &memory] {
        assert!(matches!(
            store
                .promote(&room, &operator, id, None, request, &writer)
                .await,
            Err(Error::InvalidState)
        ));
    }
    sqlx::raw_sql("DROP TRIGGER substitute ON memories; DROP TRIGGER substitute ON lessons;")
        .execute(&pool)
        .await?;

    sqlx::raw_sql(
        "CREATE FUNCTION strip_author() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN NEW.operator_key := NULL; RETURN NEW; END $$;
         CREATE TRIGGER strip_author BEFORE INSERT ON memories FOR EACH ROW EXECUTE FUNCTION strip_author();",
    ).execute(&pool).await?;
    assert!(matches!(
        store
            .promote(&room, &operator, id, None, &memory, &writer)
            .await,
        Err(Error::InvalidState)
    ));
    sqlx::query("DROP TRIGGER strip_author ON memories")
        .execute(&pool)
        .await?;

    let (a, b) = tokio::join!(
        store.promote(&room, &operator, id, None, &memory, &writer),
        store.promote(&room, &operator, id, None, &lesson, &writer)
    );
    assert!(matches!(
        (a, b),
        (Ok(_), Err(Error::IllegalTransition { .. }))
            | (Err(Error::IllegalTransition { .. }), Ok(_))
    ));
    let counts: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM memories) + (SELECT count(*) FROM lessons),
                (SELECT count(*) FROM giga_reviews), (SELECT count(*) FROM giga_promotion_targets)",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(counts, (1, 1, 1));
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn settlement_checks_nonce_and_time_after_lock(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    use std::time::Duration;
    let (store, room, _) = setup(&pool).await;
    let id = store.capture(&room, &capture("blocked")).await?;
    let lease = store.claim(&room).await?.lease.unwrap();
    let mut lock = pool.begin().await?;
    let pid: i32 =
        sqlx::query_scalar("SELECT pg_backend_pid() FROM giga_events WHERE event_id=$1 FOR UPDATE")
            .bind(id)
            .fetch_one(&mut *lock)
            .await?;
    let release = async {
        tokio::time::timeout(Duration::from_secs(3),async {
            while !sqlx::query_scalar::<_,bool>("SELECT EXISTS (SELECT FROM pg_stat_activity WHERE datname=current_database() AND $1=ANY(pg_blocking_pids(pid)))").bind(pid).fetch_one(&pool).await? {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Ok::<_,sqlx::Error>(())
        }).await??;
        sqlx::query("UPDATE giga_events SET lease_until=clock_timestamp() WHERE event_id=$1")
            .bind(id)
            .execute(&mut *lock)
            .await?;
        lock.commit().await?;
        Ok::<_, Box<dyn std::error::Error>>(())
    };
    let (result, released) = tokio::join!(
        store.settle(&room, lease, Settlement::Complete(vec![draft("turn-1")])),
        release
    );
    released?;
    assert!(matches!(result, Err(Error::StaleLease)));
    let replacement = store.claim(&room).await?.lease.unwrap();
    sqlx::query("UPDATE giga_events SET lease_nonce=gen_random_uuid() WHERE event_id=$1")
        .bind(id)
        .execute(&pool)
        .await?;
    assert!(matches!(
        store.settle(&room, replacement, Settlement::Exhaust).await,
        Err(Error::StaleLease)
    ));
    assert_eq!(store.event_status(&room, id).await?.state, Queue::Leased);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM giga_candidates")
            .fetch_one(&pool)
            .await?,
        0
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn scoped_health_and_retention_exclude_live_and_referenced_work(
    pool: PgPool,
) -> Result<(), Error> {
    let (store, east, west) = setup(&pool).await;
    let failed = store.capture(&west, &capture("one")).await?;
    store
        .settle(
            &west,
            store.claim(&west).await?.lease.unwrap(),
            Settlement::Exhaust,
        )
        .await?;
    let referenced = store.capture(&east, &capture("two")).await?;
    store
        .settle(
            &east,
            store.claim(&east).await?.lease.unwrap(),
            Settlement::Complete(vec![draft("turn-1")]),
        )
        .await?;
    let live = store.capture(&east, &capture("three")).await?;
    let limit = NonZeroU16::new(10).unwrap();
    let health = store.health(Scope::All).await?;
    assert_eq!(
        (health.backlog, health.dead_letter, health.failure_streak),
        (1, 1, 0)
    );
    assert!(health.oldest_age.is_some());
    let west_health = store.health(Scope::Room(&west)).await?;
    assert_eq!(
        (west_health.failure_streak, west_health.oldest_age),
        (1, None)
    );
    assert_eq!(store.list_purgable(Scope::All, limit).await?, [failed]);
    assert!(
        store
            .list_purgable(Scope::Room(&east), limit)
            .await?
            .is_empty()
    );
    assert_eq!(
        store
            .maintain(Scope::Room(&east), &[live, failed, referenced])
            .await?,
        0
    );
    assert_eq!(
        store
            .maintain(Scope::All, &[live, failed, referenced])
            .await?,
        1
    );
    assert_eq!(
        store
            .candidates(Scope::All, Some(Review::Pending), None, limit)
            .await?[0]
            .event_id,
        Some(referenced)
    );
    assert!(
        store
            .candidates(Scope::All, Some(Review::Promoted), None, limit)
            .await?
            .is_empty()
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
async fn wrong_operator_is_refused_at_write_and_deferred_commit(pool: PgPool) -> Result<(), Error> {
    let (store, room, _) = setup(&pool).await;
    store.capture(&room, &capture("binding")).await?;
    let lease = store.claim(&room).await?.lease.unwrap();
    store
        .settle(&room, lease, Settlement::Complete(vec![draft("turn-1")]))
        .await?;
    let candidate = store
        .candidates(Scope::Room(&room), None, None, NonZeroU16::MIN)
        .await?
        .remove(0);
    let id = PositiveId::parse(candidate.id).unwrap();
    let operator = OperatorKey::parse("op").unwrap();
    let memory = Promotion::Memory {
        title: NonEmptyText::parse("title").unwrap(),
        body: NonEmptyText::parse("body").unwrap(),
    };
    sqlx::raw_sql("INSERT INTO operators(operator_key,display_name) VALUES ('other','Other');
        CREATE FUNCTION wrong_operator() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN NEW.operator_key := 'other'; RETURN NEW; END $$;
        CREATE TRIGGER wrong_operator BEFORE INSERT ON memories FOR EACH ROW EXECUTE FUNCTION wrong_operator();").execute(&pool).await?;
    let writer = Writer { fail: false };
    assert!(matches!(
        store
            .promote(&room, &operator, id, None, &memory, &writer)
            .await,
        Err(Error::InvalidState)
    ));

    let mut tx = pool.begin().await?;
    sqlx::raw_sql("SET LOCAL athanor.giga_operator='op';
        UPDATE giga_candidates SET review_state='promoted';
        INSERT INTO memories(room,title,body,operator_key) VALUES ('east','title','body','op');
        INSERT INTO giga_promotion_targets(review_id,memory_id) SELECT review_id,id FROM giga_reviews CROSS JOIN memories;").execute(&mut *tx).await?;
    let error = tx.commit().await.unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().message(),
        "GIGA promotion requires a matching review and scoped target"
    );
    sqlx::query("DROP TRIGGER wrong_operator ON memories")
        .execute(&pool)
        .await?;
    store
        .promote(&room, &operator, id, None, &memory, &writer)
        .await?;
    Ok(())
}
