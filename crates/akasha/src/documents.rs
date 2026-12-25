use crate::{Actor, Error};
use hearth_ids::{CommonsOrRoomKey, NonEmptyText, PositiveId, Slug};
use serde::{Serialize, de::DeserializeOwned};
use sqlx::{PgPool, types::Json};

pub async fn write_design<T: Serialize + Sync>(
    pool: &PgPool,
    actor: &Actor,
    slug: &Slug,
    title: &NonEmptyText<240>,
    body: &T,
    supersedes: Option<PositiveId>,
) -> Result<i64, Error> {
    let mut tx = pool.begin().await?;
    // Stage the slug privately until the active predecessor releases the partial unique index.
    let id:i64=sqlx::query_scalar("INSERT INTO design_documents(room,slug,title,body_json)
 SELECT room,gen_random_uuid()::text,$3,$4 FROM spirits WHERE room=$1 AND operator_key=$2 AND status='active' FOR SHARE RETURNING id")
 .bind(actor.room.as_str()).bind(actor.operator.as_str()).bind(title.as_str()).bind(Json(body)).fetch_one(&mut *tx).await?;

    if let Some(old) = supersedes {
        sqlx::query("UPDATE design_documents SET authority_state='superseded',superseded_by=$1 WHERE id=$2 AND room=$3 AND authority_state='active' AND id<>$1 RETURNING id")
 .bind(id).bind(old.get()).bind(actor.room.as_str()).fetch_one(&mut *tx).await?;
    }

    sqlx::query("UPDATE design_documents SET slug=$2 WHERE id=$1")
        .bind(id)
        .bind(slug.as_str())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(id)
}

pub async fn archive_design(pool: &PgPool, actor: &Actor, id: PositiveId) -> Result<(), Error> {
    sqlx::query("UPDATE design_documents d SET authority_state='archived',archived_at=now() FROM spirits s WHERE d.id=$1 AND d.room=$2 AND d.room=s.room AND s.operator_key=$3 AND d.authority_state='active' RETURNING d.id").bind(id.get()).bind(actor.room.as_str()).bind(actor.operator.as_str()).fetch_one(pool).await?;
    Ok(())
}

pub async fn design<T: DeserializeOwned + Send + Unpin + 'static>(
    pool: &PgPool,
    actor: &Actor,
    slug: &Slug,
) -> Result<Option<(i64, String, Json<T>)>, Error> {
    Ok(sqlx::query_as("SELECT id,title,body_json FROM design_documents JOIN spirits USING(room) WHERE room=$1 AND operator_key=$2 AND slug=$3 AND authority_state='active'").bind(actor.room.as_str()).bind(actor.operator.as_str()).bind(slug.as_str()).fetch_optional(pool).await?)
}

pub async fn set_setting<T: Serialize + Sync>(
    pool: &PgPool,
    actor: &Actor,
    key: &Slug,
    value: &T,
) -> Result<(), Error> {
    sqlx::query("INSERT INTO room_settings(room,key,value_json) SELECT room,$3,$4 FROM spirits WHERE room=$1 AND operator_key=$2 AND status='active' FOR SHARE
 ON CONFLICT(room,key) DO UPDATE SET value_json=excluded.value_json,updated_at=now() RETURNING room")
 .bind(actor.room.as_str()).bind(actor.operator.as_str()).bind(key.as_str()).bind(Json(value)).fetch_one(pool).await?;
    Ok(())
}

pub async fn setting<T: DeserializeOwned + Send + Unpin + 'static>(
    pool: &PgPool,
    actor: &Actor,
    key: &Slug,
) -> Result<Option<T>, Error> {
    Ok(sqlx::query_scalar::<_,Json<T>>("SELECT value_json FROM room_settings JOIN spirits USING(room) WHERE room=$1 AND operator_key=$2 AND key=$3").bind(actor.room.as_str()).bind(actor.operator.as_str()).bind(key.as_str()).fetch_optional(pool).await?.map(|j|j.0))
}

/// Scope is a grant from the Host, not a key supplied by a page body.
pub async fn write_spellbook<T: Serialize + Sync>(
    pool: &PgPool,
    scope: &CommonsOrRoomKey,
    body: &T,
) -> Result<(), Error> {
    sqlx::query("INSERT INTO spellbook_pages(scope_key,body_json) SELECT $1,$2 WHERE $1='house' OR EXISTS(SELECT FROM spirits WHERE room=$1 AND status='active' FOR SHARE)
 ON CONFLICT(scope_key) DO UPDATE SET body_json=excluded.body_json,updated_at=now() RETURNING scope_key").bind(scope.as_str()).bind(Json(body)).fetch_one(pool).await?;
    Ok(())
}

pub async fn spellbook<T: DeserializeOwned + Send + Unpin + 'static>(
    pool: &PgPool,
    scope: &CommonsOrRoomKey,
) -> Result<Option<T>, Error> {
    Ok(
        sqlx::query_scalar::<_, Json<T>>(
            "SELECT body_json FROM spellbook_pages WHERE scope_key=$1",
        )
        .bind(scope.as_str())
        .fetch_optional(pool)
        .await?
        .map(|j| j.0),
    )
}
