use crate::{Actor, Error};
use hearth_ids::{Elevation, NonEmptyText, PositiveId};
use protocol::commands::memory::CanonWrite;
use sqlx::PgPool;

#[derive(sqlx::FromRow, Debug)]
pub struct Entity {
    pub id: i64,
    pub owner: String,
    pub subject: Option<String>,
    pub term_key: String,
    pub entity_type: String,
    pub summary: String,
    pub authority_state: String,
    pub superseded_by: Option<i64>,
}

pub enum Lookup<'a> {
    Id(PositiveId),
    Name(&'a NonEmptyText<160>),
}

pub async fn read(pool: &PgPool, actor: &Actor, key: Lookup<'_>) -> Result<Vec<Entity>, Error> {
    let (id, name) = match key {
        Lookup::Id(id) => (Some(id.get()), None),
        Lookup::Name(name) => (None, Some(name.as_str())),
    };
    Ok(sqlx::query_as("SELECT e.id,e.owner,e.subject,e.term_key,e.entity_type,e.summary,e.authority_state,s.id AS superseded_by
 FROM named_entities e LEFT JOIN named_entities s ON s.id=e.superseded_by AND s.owner=e.owner AND akasha_visible($2,s.subject,s.scope,s.min_elevation)
 WHERE e.owner IN ($1,'house') AND akasha_visible($2,e.subject,e.scope,e.min_elevation)
 AND (e.id=$3 OR (e.authority_state='active' AND lower(e.term_key)=lower($4))) ORDER BY e.id")
 .bind(actor.room.as_str()).bind(actor.operator.as_str()).bind(id).bind(name).fetch_all(pool).await?)
}

/// Host grants commons separately; ordinary room commands cannot select their authority.
pub enum Authority<'a> {
    Room(&'a Actor),
    Commons,
}
impl Authority<'_> {
    fn keys(&self) -> (&str, Option<&str>) {
        match self {
            Self::Room(a) => (a.room.as_str(), Some(a.operator.as_str())),
            Self::Commons => ("house", None),
        }
    }
}

pub async fn write(
    pool: &PgPool,
    authority: Authority<'_>,
    request: &CanonWrite,
) -> Result<i64, Error> {
    let (owner, subject) = authority.keys();

    if owner != request.owner.as_str() {
        return Err(Error::Refused("canon owner mismatch"));
    }

    let mut tx = pool.begin().await?;
    // The trigger needs an active successor before the old row can release its unique name.
    let id:i64=sqlx::query_scalar("INSERT INTO named_entities(owner,subject,scope,min_elevation,term_key,entity_type,summary)
 SELECT $1,$2,$3,$4,gen_random_uuid()::text,$5,$6 WHERE $1='house' OR EXISTS(SELECT FROM spirits WHERE room=$1 AND operator_key=$2 AND status='active' FOR SHARE) RETURNING id")
 .bind(owner).bind(subject).bind(request.scope.sql_scope()).bind(request.scope.min_elevation().map(Elevation::get)).bind(request.entity_type.as_str()).bind(request.summary.as_str()).fetch_one(&mut *tx).await?;

    if let Some(old) = request.supersedes {
        sqlx::query("UPDATE named_entities SET authority_state='superseded',superseded_by=$1 WHERE id=$2 AND owner=$3 AND subject IS NOT DISTINCT FROM $4 AND authority_state='active' AND id<>$1 RETURNING id")
 .bind(id).bind(old.get()).bind(owner).bind(subject).fetch_one(&mut *tx).await?;
    }

    sqlx::query("UPDATE named_entities SET term_key=$2 WHERE id=$1")
        .bind(id)
        .bind(request.name.as_str())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(id)
}

pub async fn archive(pool: &PgPool, authority: Authority<'_>, id: PositiveId) -> Result<(), Error> {
    let (owner, subject) = authority.keys();
    sqlx::query("UPDATE named_entities SET authority_state='archived',archived_at=now() WHERE id=$1 AND owner=$2 AND subject IS NOT DISTINCT FROM $3 AND authority_state='active' RETURNING id").bind(id.get()).bind(owner).bind(subject).fetch_one(pool).await?;
    Ok(())
}
