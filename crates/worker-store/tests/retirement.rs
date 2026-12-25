use hearth::machines::worker_lifecycle::{InstanceEvent, InstancePhase};
use hearth_ids::{RoomKey, UuidLower};
use protocol::commands::runtime::WorkerStep;
use sqlx::PgPool;
use worker_store::{Error, step};

#[sqlx::test(migrations = false)]
async fn retired_spirit_cannot_bind_or_advance_workers(
    pool: PgPool,
) -> Result<(), Box<dyn std::error::Error>> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(&pool)
        .await?;
    sqlx::raw_sql(
        "INSERT INTO operators(operator_key,display_name) VALUES ('reader','Reader');
         INSERT INTO spirits(room,operator_key,spirit_name) VALUES ('north','reader','North'),('south','reader','South')",
    ).execute(&pool).await?;

    let room = RoomKey::parse("north")?;
    let mut request = WorkerStep {
        instance_id: UuidLower::parse("00000000-0000-4000-8000-000000000001")?,
        event: InstanceEvent::BindSession,
    };
    let (phase, _) = step(pool.begin().await?, &room, &request).await?;
    assert_eq!(phase, InstancePhase::Starting);

    sqlx::query("UPDATE spirits SET status='retired', retired_at=now() WHERE room='north'")
        .execute(&pool)
        .await?;
    let fresh = WorkerStep {
        instance_id: UuidLower::parse("00000000-0000-4000-8000-000000000002")?,
        event: InstanceEvent::BindSession,
    };
    request.event = InstanceEvent::BeginWork;

    for attempt in [&fresh, &request] {
        let result = step(pool.begin().await?, &room, attempt).await;
        assert!(
            matches!(result, Err(Error::Storage(sqlx::Error::RowNotFound))),
            "{attempt:?}: {result:?}"
        );
    }

    let workers: Vec<(uuid::Uuid, Option<String>)> = sqlx::query_as(
        "SELECT swarm_id, phase FROM worker_swarms LEFT JOIN worker_instances USING(swarm_id)",
    )
    .fetch_all(&pool)
    .await?;
    assert_eq!(
        workers,
        [(request.instance_id.into_inner(), Some("starting".into()))]
    );
    Ok(())
}
