use crate::{Actor, Error};
use hearth::machines::{
    StateAtom, Transition,
    spirits::{self, SpiritLifecycle},
};
use hearth_ids::{NonEmptyText, Slug};
use protocol::commands::runtime::SpiritStep;
use sqlx::{PgPool, Postgres, Transaction};

#[derive(Debug, sqlx::FromRow)]
pub struct Spirit {
    pub room: String,
    pub spirit_name: String,
    pub operator_key: String,
    pub status: String,
}

#[must_use = "dropping rolls back the registry change"]
pub struct PendingSpirit {
    tx: Transaction<'static, Postgres>,
    record: Spirit,
    transition: Option<Transition>,
}
impl PendingSpirit {
    pub fn record(&self) -> &Spirit {
        &self.record
    }
    pub async fn commit(mut self) -> Result<(Spirit, Option<Transition>), Error> {
        sqlx::query("SELECT pg_notify('athanor_spirits',$1)")
            .bind(&self.record.room)
            .execute(&mut *self.tx)
            .await?;
        self.tx.commit().await?;
        Ok((self.record, self.transition))
    }
}

pub async fn active_spirits(pool: &PgPool) -> Result<Vec<Spirit>, Error> {
    Ok(sqlx::query_as(
        "SELECT room,spirit_name,operator_key,status FROM spirits WHERE status=$1 ORDER BY room",
    )
    .bind(SpiritLifecycle::Active.as_str())
    .fetch_all(pool)
    .await?)
}

/// Open a transaction that holds the actor's active spirit against retirement
/// and reassignment. Every other caller is refused before any record is read.
pub(crate) async fn begin_active(
    pool: &PgPool,
    actor: &Actor,
) -> Result<Transaction<'static, Postgres>, Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT 1 FROM spirits WHERE room=$1 AND operator_key=$2 AND status=$3 FOR SHARE")
        .bind(actor.room.as_str())
        .bind(actor.operator.as_str())
        .bind(SpiritLifecycle::Active.as_str())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::Refused("active spirit required"))?;

    Ok(tx)
}

pub async fn begin_summon(
    pool: &PgPool,
    actor: &Actor,
    name: &NonEmptyText<160>,
) -> Result<PendingSpirit, Error> {
    let mut tx = pool.begin().await?;
    let record=sqlx::query_as("INSERT INTO spirits(room,operator_key,spirit_name) VALUES($1,$2,$3) RETURNING room,operator_key,spirit_name,status")
 .bind(actor.room.as_str()).bind(actor.operator.as_str()).bind(name.as_str()).fetch_one(&mut *tx).await?;
    Ok(PendingSpirit {
        tx,
        record,
        transition: None,
    })
}

pub async fn begin_step(
    pool: &PgPool,
    actor: &Actor,
    step: &SpiritStep,
) -> Result<PendingSpirit, Error> {
    if step.target_room != actor.room {
        return Err(Error::Refused("wrong room"));
    }
    let mut tx = pool.begin().await?;
    let room = actor.room.as_str();
    let status: String = sqlx::query_scalar(
        "SELECT status FROM spirits WHERE room=$1 AND operator_key=$2 FOR UPDATE",
    )
    .bind(room)
    .bind(actor.operator.as_str())
    .fetch_one(&mut *tx)
    .await?;
    let from = SpiritLifecycle::parse(&status).ok_or(Error::Refused("unknown spirit status"))?;
    let (to, transition) = spirits::step(room, from, step.event)
        .map_err(|_| Error::Refused("illegal spirit transition"))?;
    let retired_at = if to == SpiritLifecycle::Retired {
        Some(chrono::Utc::now())
    } else {
        None
    };

    let record = sqlx::query_as(
        "UPDATE spirits SET status=$2,retired_at=$3 WHERE room=$1
         RETURNING room,operator_key,spirit_name,status",
    )
    .bind(room)
    .bind(to.as_str())
    .bind(retired_at)
    .fetch_one(&mut *tx)
    .await?;
    Ok(PendingSpirit {
        tx,
        record,
        transition: Some(transition),
    })
}

/// The room's registry row with its operator's display name.
#[derive(Debug, sqlx::FromRow)]
pub struct Profile {
    pub room: String,
    pub spirit_name: String,
    pub operator_key: String,
    pub operator_name: String,
    pub status: String,
}

pub async fn profile(pool: &PgPool, actor: &Actor) -> Result<Profile, Error> {
    Ok(sqlx::query_as(
        "SELECT room,spirit_name,operator_key,display_name AS operator_name,status
         FROM spirits JOIN operators USING(operator_key)
         WHERE room=$1 AND operator_key=$2 AND status=$3",
    )
    .bind(actor.room.as_str())
    .bind(actor.operator.as_str())
    .bind(SpiritLifecycle::Active.as_str())
    .fetch_one(pool)
    .await?)
}

/// Rename the active spirit, its operator, or both. Keys and lifecycle never move here.
/// The caller must not hold the spirit row on another connection.
pub async fn rename(
    pool: &PgPool,
    actor: &Actor,
    spirit: Option<&NonEmptyText<160>>,
    operator: Option<&NonEmptyText<160>>,
) -> Result<Profile, Error> {
    Ok(sqlx::query_as(
        "WITH spirit AS (
             UPDATE spirits SET spirit_name=coalesce($4,spirit_name)
             WHERE room=$1 AND operator_key=$2 AND status=$3
             RETURNING room,spirit_name,operator_key,status
         ), person AS (
             UPDATE operators o SET display_name=coalesce($5,o.display_name)
             FROM spirit s WHERE o.operator_key=s.operator_key
             RETURNING o.operator_key,o.display_name
         )
         SELECT room,spirit_name,operator_key,display_name AS operator_name,status
         FROM spirit JOIN person USING(operator_key)",
    )
    .bind(actor.room.as_str())
    .bind(actor.operator.as_str())
    .bind(SpiritLifecycle::Active.as_str())
    .bind(spirit.map(NonEmptyText::as_str))
    .bind(operator.map(NonEmptyText::as_str))
    .fetch_one(pool)
    .await?)
}

pub async fn append_text(
    pool: &PgPool,
    actor: &Actor,
    kind: &Slug,
    body: &NonEmptyText<65536>,
) -> Result<String, Error> {
    Ok(sqlx::query_scalar("INSERT INTO spirit_texts(room,doc_kind,body,sha256) SELECT room,$3,$4,encode(digest($4::text,'sha256'),'hex') FROM spirits WHERE room=$1 AND operator_key=$2 AND status=$5 FOR SHARE RETURNING sha256")
 .bind(actor.room.as_str()).bind(actor.operator.as_str()).bind(kind.as_str()).bind(body.as_str()).bind(SpiritLifecycle::Active.as_str()).fetch_one(pool).await?)
}

pub async fn latest_text(
    pool: &PgPool,
    actor: &Actor,
    kind: &Slug,
) -> Result<Option<String>, Error> {
    Ok(sqlx::query_scalar("SELECT body FROM spirit_texts JOIN spirits USING(room) WHERE room=$1 AND operator_key=$2 AND doc_kind=$3 ORDER BY id DESC LIMIT 1").bind(actor.room.as_str()).bind(actor.operator.as_str()).bind(kind.as_str()).fetch_optional(pool).await?)
}
