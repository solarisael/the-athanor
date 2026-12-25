use crate::{Actor, Error, authority::Record};
use hearth::{
    StateAtom, Transition,
    machines::{authority::RecordAuthority, spirits::SpiritLifecycle},
};
use hearth_ids::{Elevation, NonEmptyText, OperatorKey, PositiveId};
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
    /// Facts about one person: all of them, or one by name.
    Subject(&'a OperatorKey, Option<&'a NonEmptyText<160>>),
}

/// A name or subject finds active rows. History also starts from retired rows and
/// follows supersession both ways, never through a row the operator cannot see.
pub async fn read(
    pool: &PgPool,
    actor: &Actor,
    key: Lookup<'_>,
    history: bool,
) -> Result<Vec<Entity>, Error> {
    let (id, name, subject) = match key {
        Lookup::Id(id) => (Some(id.get()), None, None),
        Lookup::Name(name) => (None, Some(name), None),
        Lookup::Subject(subject, name) => (None, name, Some(subject.as_str())),
    };

    Ok(sqlx::query_as(
        "WITH RECURSIVE visible AS (
             SELECT id,owner,subject,term_key,entity_type,summary,authority_state,superseded_by
             FROM named_entities
             WHERE owner IN ($1,'house') AND akasha_visible($2,subject,scope,min_elevation)
               AND EXISTS (SELECT FROM spirits WHERE room=$1 AND status=$3)
               AND EXISTS (SELECT FROM operators WHERE operator_key=$2)
         ), lineage AS (
             SELECT v.* FROM visible v
             WHERE ($5::bigint IS NULL OR v.id=$5)
               AND ($6::text IS NULL OR lower(v.term_key)=lower($6))
               AND ($7::text IS NULL OR v.subject=$7)
               AND ($5::bigint IS NOT NULL OR $8 OR v.authority_state=$4)
             UNION
             SELECT v.* FROM visible v JOIN lineage l
               ON $8 AND v.owner=l.owner AND (v.id=l.superseded_by OR v.superseded_by=l.id)
         )
         SELECT l.id,l.owner,l.subject,l.term_key,l.entity_type,l.summary,l.authority_state,
                s.id AS superseded_by
         FROM lineage l LEFT JOIN visible s ON s.id=l.superseded_by AND s.owner=l.owner
         ORDER BY l.id",
    )
    .bind(actor.room.as_str())
    .bind(actor.operator.as_str())
    .bind(SpiritLifecycle::Active.as_str())
    .bind(RecordAuthority::Active.as_str())
    .bind(id)
    .bind(name.map(NonEmptyText::as_str))
    .bind(subject)
    .bind(history)
    .fetch_all(pool)
    .await?)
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
