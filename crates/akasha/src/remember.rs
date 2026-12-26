use crate::{Actor, Error, authority::Record, recall::Embedding};
use hearth::{
    StateAtom, Transition,
    machines::{
        authority::{self, AuthorityEvent, RecordAuthority},
        spirits::SpiritLifecycle,
    },
};
use hearth_ids::{
    CalendarDate, CommonsOrRoomKey, Elevation, NonEmptyText, PositiveId, VisibilityScope,
};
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
    insert_in(db, actor, false, title, body, scope, event_date).await
}

/// The caller's own active spirit authorizes the write, even when the row lands in the commons.
async fn insert_in(
    db: &mut PgConnection,
    actor: &Actor,
    commons: bool,
    title: &NonEmptyText<240>,
    body: &NonEmptyText<65536>,
    scope: VisibilityScope,
    event_date: Option<CalendarDate>,
) -> Result<PositiveId, Error> {
    let id = sqlx::query_scalar(
        "INSERT INTO memories(room,operator_key,title,body,scope,min_elevation,event_date)
         SELECT CASE WHEN $9 THEN akasha_commons_room() ELSE room END,$2,$3,$4,$5,$6,$7
         FROM spirits
         WHERE room=$1 AND operator_key=$2 AND status=$8 FOR SHARE RETURNING id",
    )
    .bind(actor.room.as_str())
    .bind(actor.operator.as_str())
    .bind(title.as_str())
    .bind(body.as_str())
    .bind(scope.sql_scope())
    .bind(scope.min_elevation().map(Elevation::get))
    .bind(event_date.map(CalendarDate::as_naive))
    .bind(SpiritLifecycle::Active.as_str())
    .bind(commons)
    .fetch_one(db)
    .await?;

    PositiveId::parse(id).map_err(|_| Error::Refused("invalid memory identity"))
}

/// Commons rooms stay retired, so the room-bound authority path cannot reach their records.
/// Only the operator who wrote a commons memory may replace it.
async fn supersede_commons(
    db: &mut PgConnection,
    actor: &Actor,
    old: PositiveId,
    new: PositiveId,
) -> Result<Transition, Error> {
    sqlx::query(
        "SELECT 1 FROM memories m JOIN akasha_commons_rooms USING(room)
         WHERE m.id=$1 AND m.operator_key=$2 AND m.authority_state=$3 AND m.kind<>'paper-boat'
         FOR UPDATE OF m",
    )
    .bind(old.get())
    .bind(actor.operator.as_str())
    .bind(RecordAuthority::Active.as_str())
    .fetch_one(&mut *db)
    .await?;

    let (to, receipt) = authority::step(
        old.get().to_string(),
        RecordAuthority::Active,
        AuthorityEvent::Supersede,
    )
    .map_err(|_| Error::Refused("illegal record transition"))?;

    sqlx::query("UPDATE memories SET authority_state=$2, superseded_by=$3 WHERE id=$1")
        .bind(old.get())
        .bind(to.as_str())
        .bind(new.get())
        .execute(db)
        .await?;

    Ok(receipt)
}

/// Uses a savepoint so a rejected replacement cannot leak a new memory into the caller's commit.
pub async fn write(
    tx: &mut Transaction<'_, Postgres>,
    actor: &Actor,
    request: &RememberWrite,
    embedding: Option<&Embedding>,
) -> Result<(i64, Option<Transition>), Error> {
    let RememberWrite::Memory {
        room,
        title,
        body,
        scope,
        event_date,
        supersedes,
    } = request
    else {
        return Err(Error::Refused("lesson writes belong to lessons"));
    };
    let commons = match room {
        None => false,
        Some(CommonsOrRoomKey::Commons) => true,
        Some(CommonsOrRoomKey::Room(room)) if *room == actor.room => false,
        Some(CommonsOrRoomKey::Room(_)) => {
            return Err(Error::Refused("memory belongs to another room"));
        }
    };

    let mut save = tx.begin().await?;
    let new = insert_in(&mut save, actor, commons, title, body, *scope, *event_date).await?;
    let id = new.get();

    let receipt = match supersedes {
        Some(old) if commons => Some(supersede_commons(&mut save, actor, *old, new).await?),
        _ => {
            Record::Memory(actor)
                .supersede(&mut save, *supersedes, id)
                .await?
        }
    };

    if let Some(vector) = embedding {
        sqlx::query(
            "INSERT INTO akasha_embeddings(memory_id,model,embedding)
             SELECT id,$2,$3 FROM memories WHERE id=$1 AND body=$4 RETURNING memory_id",
        )
        .bind(id)
        .bind(vector.model.as_str())
        .bind(&vector.values)
        .bind(vector.input.as_str())
        .fetch_one(&mut *save)
        .await?;
    }

    save.commit().await?;
    Ok((id, receipt))
}

pub async fn archive(pool: &PgPool, actor: &Actor, id: PositiveId) -> Result<Transition, Error> {
    Record::Memory(actor).archive(pool, id).await
}

pub async fn amend(pool: &PgPool, actor: &Actor, request: &AmendMemory) -> Result<i64, Error> {
    Ok(sqlx::query_scalar(
        "INSERT INTO memory_amendments(memory_id,changed)
         SELECT m.id,$4 FROM memories m JOIN spirits s ON s.room=$2 AND s.operator_key=m.operator_key
         WHERE m.id=$1 AND m.operator_key=$3 AND m.authority_state=$5 AND s.status=$6
           AND (m.room=s.room OR (m.scope='company' AND m.kind<>'paper-boat'
                AND EXISTS (SELECT FROM akasha_commons_rooms c WHERE c.room=m.room)))
         FOR SHARE OF s FOR UPDATE OF m RETURNING id",
    )
    .bind(request.target_id.get())
    .bind(actor.room.as_str())
    .bind(actor.operator.as_str())
    .bind(request.changed.as_str())
    .bind(RecordAuthority::Active.as_str())
    .bind(SpiritLifecycle::Active.as_str())
    .fetch_one(pool)
    .await?)
}
