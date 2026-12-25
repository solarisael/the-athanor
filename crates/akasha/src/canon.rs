use crate::{Actor, Error, authority::Record};
use hearth::{
    StateAtom, Transition,
    machines::{authority::RecordAuthority, spirits::SpiritLifecycle},
};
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
 AND EXISTS (SELECT 1 FROM spirits WHERE room=$1 AND status=$5)
 AND EXISTS (SELECT 1 FROM operators WHERE operator_key=$2)
 AND (e.id=$3 OR (e.authority_state=$6 AND lower(e.term_key)=lower($4))) ORDER BY e.id")
 .bind(actor.room.as_str()).bind(actor.operator.as_str()).bind(id).bind(name)
 .bind(SpiritLifecycle::Active.as_str()).bind(RecordAuthority::Active.as_str()).fetch_all(pool).await?)
}

/// Host grants commons separately; ordinary room commands cannot select their authority.
#[derive(Clone, Copy)]
pub enum Authority<'a> {
    Room(&'a Actor),
    Commons,
}
impl<'a> Authority<'a> {
    pub(crate) fn keys(self) -> (&'a str, Option<&'a str>) {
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
) -> Result<(i64, Option<Transition>), Error> {
    let (owner, subject) = authority.keys();

    if owner != request.owner.as_str() {
        return Err(Error::Refused("canon owner mismatch"));
    }

    let mut tx = pool.begin().await?;
    // The trigger needs an active successor before the old row can release its unique name.
    let id = sqlx::query_scalar(
        "INSERT INTO named_entities(owner,subject,scope,min_elevation,term_key,entity_type,summary)
         SELECT $1,$2,$3,$4,gen_random_uuid()::text,$5,$6
         WHERE $2::text IS NULL OR EXISTS(
            SELECT FROM spirits WHERE room=$1 AND operator_key=$2 AND status=$7 FOR SHARE
         ) RETURNING id",
    )
    .bind(owner)
    .bind(subject)
    .bind(request.scope.sql_scope())
    .bind(request.scope.min_elevation().map(Elevation::get))
    .bind(request.entity_type.as_str())
    .bind(request.summary.as_str())
    .bind(SpiritLifecycle::Active.as_str())
    .fetch_one(&mut *tx)
    .await?;

    let receipt = Record::Canon(authority)
        .supersede(&mut tx, request.supersedes, id)
        .await?;

    sqlx::query("UPDATE named_entities SET term_key=$2 WHERE id=$1")
        .bind(id)
        .bind(request.name.as_str())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok((id, receipt))
}

pub async fn archive(
    pool: &PgPool,
    authority: Authority<'_>,
    id: PositiveId,
) -> Result<Transition, Error> {
    Record::Canon(authority).archive(pool, id).await
}
