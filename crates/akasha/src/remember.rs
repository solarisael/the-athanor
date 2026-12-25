use crate::{Actor, Error, recall::Embedding};
use hearth_ids::{CalendarDate, Elevation, NonEmptyText, PositiveId, VisibilityScope};
use protocol::commands::memory::{AmendMemory, RememberWrite};
use sqlx::{Acquire, PgConnection, PgPool, Postgres, Transaction};

/// Insert one memory on the caller's connection, without a nested transaction.
/// A promotion can thus prove that the new row belongs to its audit transaction.
pub async fn insert(
    db: &mut PgConnection,
    actor: &Actor,
    title: &NonEmptyText<240>,
    body: &NonEmptyText<65536>,
    scope: VisibilityScope,
    event_date: Option<CalendarDate>,
) -> Result<PositiveId, Error> {
    let id = sqlx::query_scalar(
        "INSERT INTO memories(room,operator_key,title,body,scope,min_elevation,event_date)
         SELECT room,$2,$3,$4,$5,$6,$7 FROM spirits
         WHERE room=$1 AND status='active' FOR SHARE RETURNING id",
    )
    .bind(actor.room.as_str())
    .bind(actor.operator.as_str())
    .bind(title.as_str())
    .bind(body.as_str())
    .bind(scope.sql_scope())
    .bind(scope.min_elevation().map(Elevation::get))
    .bind(event_date.map(CalendarDate::as_naive))
    .fetch_one(db)
    .await?;

    PositiveId::parse(id).map_err(|_| Error::Refused("invalid memory identity"))
}

/// Uses a savepoint so a rejected replacement cannot leak a new memory into the caller's commit.
pub async fn write(
    tx: &mut Transaction<'_, Postgres>,
    actor: &Actor,
    request: &RememberWrite,
    embedding: Option<&Embedding>,
) -> Result<i64, Error> {
    let RememberWrite::Memory {
        title,
        body,
        scope,
        event_date,
        supersedes,
    } = request
    else {
        return Err(Error::Refused("lesson writes belong to lessons"));
    };
    let mut save = tx.begin().await?;
    let id = insert(&mut save, actor, title, body, *scope, *event_date)
        .await?
        .get();

    if let Some(old) = supersedes {
        transition(&mut save, actor, *old, Some(id)).await?;
    }
    if let Some(vector) = embedding {
        sqlx::query("INSERT INTO akasha_embeddings(memory_id,model,embedding) SELECT id,$2,$3 FROM memories WHERE id=$1 AND body=$4 RETURNING memory_id")
 .bind(id).bind(&vector.model).bind(&vector.values).bind(&vector.input).fetch_one(&mut *save).await?;
    }
    save.commit().await?;
    Ok(id)
}

pub async fn archive(pool: &PgPool, actor: &Actor, id: PositiveId) -> Result<(), Error> {
    let mut tx = pool.begin().await?;
    transition(&mut tx, actor, id, None).await?;
    tx.commit().await?;
    Ok(())
}

async fn transition(
    tx: &mut Transaction<'_, Postgres>,
    actor: &Actor,
    id: PositiveId,
    next: Option<i64>,
) -> Result<(), Error> {
    sqlx::query("UPDATE memories SET superseded_by=$4,authority_state=CASE WHEN $4::bigint IS NULL THEN 'archived' ELSE 'superseded' END,
 archived_at=CASE WHEN $4 IS NULL THEN now() END WHERE id=$1 AND room=$2 AND operator_key=$3 AND authority_state='active' AND id IS DISTINCT FROM $4 RETURNING id")
 .bind(id.get()).bind(actor.room.as_str()).bind(actor.operator.as_str()).bind(next).fetch_one(&mut **tx).await?;
    Ok(())
}

pub async fn amend(pool: &PgPool, actor: &Actor, request: &AmendMemory) -> Result<i64, Error> {
    Ok(sqlx::query_scalar("INSERT INTO memory_amendments(memory_id,changed)
 SELECT id,$4 FROM memories WHERE id=$1 AND room=$2 AND operator_key=$3 AND authority_state='active' FOR UPDATE RETURNING id")
 .bind(request.target_id.get()).bind(actor.room.as_str()).bind(actor.operator.as_str()).bind(request.changed.as_str()).fetch_one(pool).await?)
}
