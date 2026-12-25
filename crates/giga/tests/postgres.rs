use giga::{
    CandidateDraft, CandidateScope, Capture, Classifier, ClassifierFailure, Error, MemoryWriter,
    Promotion, PromotionReceipt, RecallReader, RoomWorker, RunOutcome, Settlement, Source,
    SourceRole, Store,
};
use hearth::machines::giga::{
    GigaQueueState as Queue, GigaReviewEvent as Event, GigaReviewState as Review,
    GigaWorkerEvent as Worker,
};
use hearth_ids::{NonEmptyText, PositiveId, RoomKey, Sha256Hex, Slug};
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
    assert_eq!(store.purge(&east, &[id, child, other]).await.unwrap(), 0);

    let mut lock = pool.begin().await.unwrap();
    sqlx::query("SELECT event_id FROM giga_events WHERE event_id = $1 FOR UPDATE")
        .bind(id)
        .execute(&mut *lock)
        .await
        .unwrap();
    let second = store.claim(&east).await.unwrap().unwrap();
    assert_eq!(second.event_id(), child);
    assert_eq!(
        store
            .settle(&east, second, Settlement::Retry)
            .await
            .unwrap(),
        Queue::Pending
    );
    lock.rollback().await.unwrap();

    let old = store.claim(&east).await.unwrap().unwrap();
    assert_eq!(old.event_id(), id);
    assert_eq!(store.purge(&east, &[id]).await.unwrap(), 0);
    sqlx::query("UPDATE giga_events SET lease_until = '-infinity' WHERE event_id = $1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let current = store.claim(&east).await.unwrap().unwrap();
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
            .unwrap(),
        Queue::Done
    );
    assert_eq!(store.purge(&east, &[id, child, other]).await.unwrap(), 1);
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
        let lease = store.claim(&east).await.unwrap().unwrap();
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
    assert!(store.claim(&east).await.unwrap().is_none());
    let status = store.event_status(&east, id).await.unwrap();
    assert_eq!(status.state, Queue::DeadLetter);
    assert_eq!(status.attempts, attempt);
    assert!(
        store
            .candidates(CandidateScope::Room(&east), None, NonZeroU16::MIN)
            .await
            .unwrap()
            .is_empty()
    );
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
        title: &NonEmptyText<240>,
        body: &NonEmptyText<65536>,
    ) -> Result<PositiveId, Error> {
        let id = sqlx::query_scalar(
            "INSERT INTO memories(room, title, body) VALUES ($1, $2, $3) RETURNING id",
        )
        .bind(room.as_str())
        .bind(title.as_str())
        .bind(body.as_str())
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
    let mut worker = RoomWorker::new(east.clone());
    let event_id = store.capture(&east, &capture("first")).await.unwrap();
    assert!(matches!(
        worker
            .run_once(&store, &Comparison, &Classify("turn-1"))
            .await,
        Err(Error::InvalidState)
    ));
    worker.transition(Worker::Enable).unwrap();
    assert_eq!(
        worker
            .run_once(&store, &Comparison, &Classify("turn-1"))
            .await
            .unwrap(),
        RunOutcome::Settled {
            event_id,
            state: Queue::Done,
            failure: None
        }
    );
    let poisoned = store.capture(&east, &capture("second")).await.unwrap();
    assert_eq!(
        worker
            .run_once(&store, &Comparison, &Classify("known-memory"))
            .await
            .unwrap(),
        RunOutcome::Settled {
            event_id: poisoned,
            state: Queue::DeadLetter,
            failure: Some(ClassifierFailure::InvalidEvidence)
        }
    );
    worker.transition(Worker::BeginClose).unwrap();
    worker.transition(Worker::Closed).unwrap();
    assert_eq!(store.purge(&east, &[event_id, poisoned]).await.unwrap(), 1);
    let limit = NonZeroU16::MIN;
    let row = store
        .candidates(CandidateScope::Room(&east), None, limit)
        .await
        .unwrap()
        .pop()
        .unwrap();
    let id = PositiveId::parse(row.id).unwrap();
    assert_eq!(row.proof_ids, ["turn-1"]);
    assert_eq!(row.event_id, Some(event_id));
    assert!(
        store
            .candidates(CandidateScope::Room(&west), None, limit)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        store
            .candidates(CandidateScope::All, Some(id), limit)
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
            .promote(&east, id, None, &memory, &Writer { fail: true })
            .await,
        Err(Error::InvalidInput)
    ));
    assert_eq!(
        store
            .candidates(CandidateScope::All, None, limit)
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
            .promote(&east, id, None, &memory, &Writer { fail: false })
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
        .promote(&east, id, None, &memory, &Writer { fail: false })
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
            .promote(&east, id, None, &memory, &Writer { fail: false })
            .await,
        Err(Error::IllegalTransition { .. })
    ));

    store.capture(&west, &capture("third")).await.unwrap();
    let lease = store.claim(&west).await.unwrap().unwrap();
    store
        .settle(&west, lease, Settlement::Complete(vec![draft("turn-1")]))
        .await
        .unwrap();
    let candidate = store
        .candidates(CandidateScope::Room(&west), None, limit)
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
async fn settlement_checks_nonce_and_time_after_lock(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    use std::time::Duration;
    let (store, room, _) = setup(&pool).await;
    let id = store.capture(&room, &capture("blocked")).await?;
    let lease = store.claim(&room).await?.unwrap();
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
    let replacement = store.claim(&room).await?.unwrap();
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
