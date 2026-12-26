//! Worker lifetimes and notebooks. The caller supplies the authenticated room.
pub mod notebooks;
pub mod task_orihon;
use hearth::{
    StateAtom, Transition,
    machines::spirits::SpiritLifecycle,
    machines::worker_lifecycle::{
        InstanceEvent, InstancePhase, SwarmEvent, SwarmState, step_instance, step_swarm,
    },
};
use hearth_ids::RoomKey;
use protocol::commands::runtime::WorkerStep;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;

pub async fn install(pool: &PgPool) -> sqlx::Result<()> {
    sqlx::raw_sql(include_str!("../sql/install.sql"))
        .execute(pool)
        .await?;
    Ok(())
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Worker storage operation failed")]
    Storage(#[from] sqlx::Error),
    #[error("Invalid persisted worker state")]
    InvalidState,
    #[error("Worker event not permitted in the current phase")]
    IllegalTransition,
}

/// Commits reservation, instance edge and any final swarm disposal together.
pub async fn step(
    mut tx: Transaction<'_, Postgres>,
    room: &RoomKey,
    request: &WorkerStep,
) -> Result<(InstancePhase, Vec<Transition>), Error> {
    // Hold retirement off through reservation and the final swarm update.
    sqlx::query("SELECT 1 FROM spirits WHERE room=$1 AND status=$2 FOR SHARE")
        .bind(room.as_str())
        .bind(SpiritLifecycle::Active.as_str())
        .fetch_one(&mut *tx)
        .await?;

    let instance = request.instance_id.into_inner();

    if request.event == InstanceEvent::BindSession {
        reserve(&mut tx, room, instance).await?;
    }

    // Serialize siblings on their swarm before testing whether this is the last retirement.
    let (swarm, state, phase): (Uuid, String, String) = sqlx::query_as(
        "SELECT swarm_id,state,phase FROM worker_swarms JOIN worker_instances USING(swarm_id)
         WHERE instance_id=$1 AND room=$2 FOR UPDATE OF worker_swarms,worker_instances",
    )
    .bind(instance)
    .bind(room.as_str())
    .fetch_one(&mut *tx)
    .await?;
    let current = InstancePhase::parse(&phase).ok_or(Error::InvalidState)?;
    let (next, change) = step_instance(instance.to_string(), current, request.event)
        .map_err(|_| Error::IllegalTransition)?;

    sqlx::query("UPDATE worker_instances SET phase=$2 WHERE instance_id=$1")
        .bind(instance)
        .bind(next.as_str())
        .execute(&mut *tx)
        .await?;
    let mut changes = vec![change];

    if next == InstancePhase::Retired {
        let state = SwarmState::parse(&state).ok_or(Error::InvalidState)?;
        let (disposed, change) = step_swarm(swarm.to_string(), state, SwarmEvent::Dispose)
            .map_err(|_| Error::IllegalTransition)?;
        let result = sqlx::query(
            "UPDATE worker_swarms SET state=$2 WHERE swarm_id=$1
             AND NOT EXISTS (SELECT FROM worker_instances WHERE swarm_id=$1 AND phase<>$3)",
        )
        .bind(swarm)
        .bind(disposed.as_str())
        .bind(next.as_str())
        .execute(&mut *tx)
        .await?;

        if result.rows_affected() == 1 {
            changes.push(change);
        }
    }

    tx.commit().await?;
    Ok((next, changes))
}

async fn reserve(db: &mut PgConnection, room: &RoomKey, id: Uuid) -> Result<(), sqlx::Error> {
    // A pre-reserved worker may belong to a larger swarm. Never create a second
    // swarm on a retry, nor attach a fresh worker to another room's swarm.
    sqlx::query(
        "WITH created AS (
         INSERT INTO worker_swarms(swarm_id,room,state)
         SELECT $1,$2,$3 WHERE NOT EXISTS (SELECT FROM worker_instances WHERE instance_id=$1)
         ON CONFLICT (swarm_id) DO NOTHING RETURNING swarm_id
     ) INSERT INTO worker_instances(instance_id,swarm_id,phase)
         SELECT $1,swarm_id,$4 FROM created",
    )
    .bind(id)
    .bind(room.as_str())
    .bind(SwarmState::Open.as_str())
    .bind(InstancePhase::Reserved.as_str())
    .execute(db)
    .await?;

    Ok(())
}
