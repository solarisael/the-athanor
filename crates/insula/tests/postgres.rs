use std::{num::NonZeroUsize, time::Duration};

use chrono::{DateTime, Utc};
use hearth::machines::Transition;
use hearth_ids::{CommonsOrRoomKey, NonEmptyText, Slug};
use insula::EmitError;
use insula::{
    DrainError, IngestError, Insula, Observation, ObservationScope, Outcome, Phase, Telemetry,
};
use sqlx::PgPool;
use uuid::Uuid;

async fn install(pool: &PgPool) {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(pool)
        .await
        .unwrap();
    insula::install(pool).await.unwrap();
}

fn store(pool: &PgPool, house: &str) -> Insula {
    Insula::new(pool.clone(), Slug::parse(house).unwrap())
}

fn date(time: &str) -> DateTime<Utc> {
    time.parse().unwrap()
}

fn transition() -> Transition {
    Transition {
        machine: "hallway_knock",
        subject_id: "knock:123".into(),
        from: "requested",
        event: "claim",
        to: "claimed",
    }
}

fn scope(session: &str) -> ObservationScope {
    ObservationScope {
        room: CommonsOrRoomKey::parse("test-room").unwrap(),
        session_id: NonEmptyText::parse(session).unwrap(),
    }
}

fn observation(id: u128) -> Observation {
    Observation {
        event_id: Uuid::from_u128(id),
        span_id: Uuid::from_u128(10),
        trace_id: Uuid::from_u128(11),
        parent_span_id: None,
        operation: Slug::parse("recall").unwrap(),
        phase: Phase::End,
        outcome: Outcome::Ok,
        observed_at: date("2026-12-25T00:02:00Z"),
        duration_us: Some(42),
    }
}

#[sqlx::test(migrations = false)]
async fn utc_rollup_separates_houses_and_commits_with_attribution(pool: PgPool) {
    install(&pool).await;
    let first = store(&pool, "first");
    let second = store(&pool, "second");
    let time = date("2026-12-25T00:02:00Z");
    let prior = date("2026-12-24T23:59:00Z");
    let edge = transition();

    first.record_transition(&edge, time).await.unwrap();
    first.record_transition(&edge, time).await.unwrap();
    second.record_transition(&edge, time).await.unwrap();
    first.record_transition(&edge, prior).await.unwrap();
    insula::install(&pool).await.unwrap();

    let edges = first.daily_edges(time.date_naive()).await.unwrap();
    assert_eq!(edges.len(), 1);
    assert_eq!(edges[0].transition_count, 2);
    assert_eq!(edges[0].event_name, "claim");
    assert_eq!(
        second.daily_edges(time.date_naive()).await.unwrap()[0].transition_count,
        1
    );
    assert_eq!(
        first.daily_edges(prior.date_naive()).await.unwrap()[0].transition_count,
        1
    );
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT house_id, subject_id FROM insula_transition_houses
         JOIN insula_transitions ON id = transition_id ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        rows.iter()
            .map(|(house, _)| house.as_str())
            .collect::<Vec<_>>(),
        ["first", "first", "second", "first"]
    );
    assert_eq!(rows[0].1, "knock:123");
    assert!(
        sqlx::query("UPDATE insula_transition_houses SET house_id = 'forged'")
            .execute(&pool)
            .await
            .is_err()
    );
    assert!(
        sqlx::query("TRUNCATE insula_transition_houses")
            .execute(&pool)
            .await
            .is_err()
    );
}

#[sqlx::test(migrations = false)]
async fn observation_replay_is_scoped_and_conflict_rolls_back_other_events(pool: PgPool) {
    install(&pool).await;
    let first = store(&pool, "first");
    let second = store(&pool, "second");
    let session = scope("real-session");
    let ordinary = observation(1);
    let mut changed = ordinary.clone();
    changed.outcome = Outcome::Error;

    let (left, right) = tokio::join!(
        first.ingest(&session, std::slice::from_ref(&ordinary)),
        first.ingest(&session, std::slice::from_ref(&ordinary)),
    );
    assert_eq!(left.unwrap() + right.unwrap(), 1);
    let mut renamed = session.clone();
    renamed.room = CommonsOrRoomKey::parse("renamed-room").unwrap();
    assert_eq!(
        first
            .ingest(&renamed, std::slice::from_ref(&ordinary))
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        second
            .ingest(&session, std::slice::from_ref(&changed))
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        first
            .ingest(&scope("another-session"), std::slice::from_ref(&changed))
            .await
            .unwrap(),
        1
    );
    assert!(matches!(
        first.ingest(&session, &[observation(2), changed]).await,
        Err(IngestError::EventConflict)
    ));

    let mut bad = observation(3);
    bad.parent_span_id = Some(bad.span_id);
    let Err(IngestError::Database(sqlx::Error::Database(err))) =
        first.ingest(&session, &[bad]).await
    else {
        panic!("self-parented observation was not rejected by PostgreSQL");
    };
    assert_eq!(err.code().as_deref(), Some("23514"));
    assert!(matches!(
        first.ingest(&session, &vec![ordinary; 129]).await,
        Err(IngestError::BatchTooLarge)
    ));
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT house_id, session_id, outcome FROM insula_observations ORDER BY house_id, session_id",
    ).fetch_all(&pool).await.unwrap();
    assert_eq!(
        rows,
        [
            ("first".into(), "another-session".into(), "error".into()),
            ("first".into(), "real-session".into(), "ok".into()),
            ("second".into(), "real-session".into(), "error".into()),
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn writer_drains_both_kinds_and_refuses_after_shutdown(pool: PgPool) {
    install(&pool).await;
    let insula = store(&pool, "first");
    let (emitter, writer) = insula.clone().spawn_writer(NonZeroUsize::new(2).unwrap());
    let time = date("2026-12-25T00:02:00Z");

    emitter
        .try_emit(Telemetry::Transition(transition(), time))
        .unwrap();
    emitter
        .try_emit(Telemetry::Observation(
            scope("real-session"),
            observation(1),
        ))
        .unwrap();
    assert!(
        matches!(emitter.try_emit(Telemetry::Transition(transition(), time)), Err(err) if matches!(*err, EmitError::Full(_)))
    );
    assert_eq!(
        writer
            .shutdown(Duration::from_secs(5))
            .await
            .unwrap()
            .processed,
        2
    );
    assert!(
        matches!(emitter.try_emit(Telemetry::Transition(transition(), time)), Err(err) if matches!(*err, EmitError::Closed(_)))
    );
    assert_eq!(
        insula.daily_edges(time.date_naive()).await.unwrap()[0].transition_count,
        1
    );
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM insula_observations WHERE house_id = 'first'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 1);
}

#[sqlx::test(migrations = false)]
async fn writer_reports_failed_persistence_and_closes_admission(pool: PgPool) {
    install(&pool).await;
    let (emitter, writer) = store(&pool, "first").spawn_writer(NonZeroUsize::new(2).unwrap());
    let mut bad = observation(1);
    bad.duration_us = Some(-1);
    emitter
        .try_emit(Telemetry::Observation(scope("session"), bad))
        .unwrap();
    emitter
        .try_emit(Telemetry::Observation(scope("session"), observation(2)))
        .unwrap();

    assert!(matches!(
        writer.shutdown(Duration::from_secs(5)).await,
        Err(insula::DrainError::Observation(
            insula::IngestError::Database(_)
        ))
    ));
    let report = emitter.report();
    assert_eq!((report.processed, report.unaccounted), (1, 1));
    let stored: Uuid = sqlx::query_scalar("SELECT event_id FROM insula_observations")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(stored, Uuid::from_u128(2));
    assert!(
        matches!(emitter.try_emit(Telemetry::Observation(scope("session"),observation(2))), Err(err) if matches!(*err, EmitError::Closed(_)))
    );
}

#[sqlx::test(migrations = false)]
async fn blocked_sql_cannot_prevent_deadline_shutdown(pool: PgPool) {
    install(&pool).await;
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE insula_transitions IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let (emitter, writer) = store(&pool, "first").spawn_writer(NonZeroUsize::new(1).unwrap());
    let time = date("2026-12-25T00:02:00Z");
    emitter
        .try_emit(Telemetry::Transition(transition(), time))
        .unwrap();

    let shutdown = writer.shutdown(Duration::from_millis(100));
    tokio::pin!(shutdown);
    tokio::select! {
        biased;
        result = &mut shutdown => panic!("SQL should still be blocked: {result:?}"),
        _ = tokio::task::yield_now() => {}
    }
    assert!(matches!(
        emitter.clone().try_emit(Telemetry::Observation(scope("session"), observation(2))),
        Err(err) if matches!(*err, EmitError::Closed(_))
    ));
    assert!(matches!(shutdown.await, Err(DrainError::Deadline)));
    assert_eq!(emitter.report().unaccounted, 1);
    assert!(
        matches!(emitter.try_emit(Telemetry::Transition(transition(), time)), Err(err) if matches!(*err, EmitError::Closed(_)))
    );
    lock.rollback().await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn transition_replay_counts_one_raw_move_per_house(pool: PgPool) {
    install(&pool).await;
    let first = store(&pool, "first");
    let second = store(&pool, "second");
    let time = date("2026-12-24T23:59:59.999999999Z");
    let id = Uuid::from_u128(31);
    let edge = transition();
    let (left, right) = tokio::join!(
        first.record_transition_once(id, &edge, time),
        first.record_transition_once(id, &edge, time),
    );
    assert_ne!(left.unwrap(), right.unwrap());
    let mut other = transition();
    other.subject_id = "knock:456".into();
    assert!(matches!(
        first.record_transition_once(id, &other, time).await,
        Err(sqlx::Error::InvalidArgument(_))
    ));
    assert!(
        second
            .record_transition_once(id, &other, time)
            .await
            .unwrap()
    );

    let (emitter, writer) = first.clone().spawn_writer(NonZeroUsize::MIN);
    emitter
        .try_emit(Telemetry::TransitionOnce(id, edge, time))
        .unwrap();
    assert_eq!(
        writer
            .shutdown(Duration::from_secs(3))
            .await
            .unwrap()
            .processed,
        1
    );
    let raw: i64 = sqlx::query_scalar("SELECT count(*) FROM insula_transitions")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(raw, 2);
    for house in [first, second] {
        assert_eq!(
            house.daily_edges(time.date_naive()).await.unwrap()[0].transition_count,
            1
        );
    }
}

#[sqlx::test(migrations = false)]
async fn enqueue_rejects_oversized_or_nonmechanical_subjects_before_admission(pool: PgPool) {
    install(&pool).await;
    let first = store(&pool, "first");
    let time = date("2026-12-25T00:01:00Z");
    let (emitter, writer) = first.clone().spawn_writer(NonZeroUsize::MIN);
    for subject_id in ["a'; --".into(), "x".repeat(257)] {
        let edge = Transition {
            subject_id,
            ..transition()
        };
        assert!(matches!(
            first.record_transition(&edge, time).await,
            Err(sqlx::Error::InvalidArgument(_))
        ));
        assert!(
            matches!(emitter.try_emit(Telemetry::Transition(edge, time)), Err(err) if matches!(*err, EmitError::InvalidTransition(_)))
        );
    }
    emitter
        .try_emit(Telemetry::Transition(transition(), time))
        .unwrap();
    let report = writer.shutdown(Duration::from_secs(3)).await.unwrap();
    assert_eq!((report.processed, report.unaccounted), (1, 0));
}

#[sqlx::test(migrations = false)]
async fn observation_replay_preserves_utc_day_and_rejects_changed_batch_twins(pool: PgPool) {
    install(&pool).await;
    let first = store(&pool, "first");
    let session = scope("session");
    let mut event = observation(17);
    event.observed_at = date("2026-12-24T23:59:59.999999999Z");
    let mut twin = event.clone();
    twin.duration_us = None;
    assert!(matches!(
        first.ingest(&session, &[event.clone(), twin]).await,
        Err(IngestError::EventConflict)
    ));
    assert_eq!(
        first
            .ingest(&session, std::slice::from_ref(&event))
            .await
            .unwrap(),
        1
    );
    let stored: DateTime<Utc> = sqlx::query_scalar("SELECT observed_at FROM insula_observations")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(stored, date("2026-12-24T23:59:59.999999Z"));
    event.observed_at = date("2026-12-25T00:00:00Z");
    assert!(matches!(
        first.ingest(&session, &[event]).await,
        Err(IngestError::EventConflict)
    ));
    let mut start = observation(18);
    start.phase = Phase::Start;
    assert!(
        matches!(first.ingest(&session, &[start]).await, Err(IngestError::Database(sqlx::Error::Database(err))) if err.code().as_deref() == Some("23514"))
    );
}
