use crate::{Actor, Error, canon::Authority};
use hearth::{
    StateAtom, Transition,
    machines::{
        authority::{self, AuthorityEvent, RecordAuthority},
        spirits::SpiritLifecycle,
    },
};
use hearth_ids::PositiveId;
use sqlx::{PgPool, Postgres, Transaction};

pub(crate) enum Record<'a> {
    Memory(&'a Actor),
    Canon(Authority<'a>),
    Design(&'a Actor),
}

impl Record<'_> {
    pub async fn archive(self, pool: &PgPool, id: PositiveId) -> Result<Transition, Error> {
        let mut tx = pool.begin().await?;
        let receipt = self.transition(&mut tx, id, None).await?;
        tx.commit().await?;
        Ok(receipt)
    }

    pub async fn supersede(
        self,
        tx: &mut Transaction<'_, Postgres>,
        old: Option<PositiveId>,
        new: i64,
    ) -> Result<Option<Transition>, Error> {
        let Some(id) = old else { return Ok(None) };
        Ok(Some(self.transition(tx, id, Some(new)).await?))
    }

    async fn transition(
        self,
        tx: &mut Transaction<'_, Postgres>,
        id: PositiveId,
        successor: Option<i64>,
    ) -> Result<Transition, Error> {
        let (lock, update, (owner, subject)) = match self {
            Self::Memory(actor) => (
                "SELECT authority_state FROM memories WHERE id=$1 AND room=$2 AND operator_key=$3 FOR UPDATE",
                "UPDATE memories SET authority_state=$2, superseded_by=$3, archived_at=$4 WHERE id=$1 RETURNING id",
                Authority::Room(actor).keys(),
            ),
            Self::Design(actor) => (
                "SELECT authority_state FROM design_documents WHERE id=$1 AND room=$2 FOR UPDATE",
                "UPDATE design_documents SET authority_state=$2, superseded_by=$3, archived_at=$4 WHERE id=$1 RETURNING id",
                Authority::Room(actor).keys(),
            ),
            Self::Canon(grant) => (
                "SELECT authority_state FROM named_entities WHERE id=$1 AND owner=$2 AND subject IS NOT DISTINCT FROM $3 FOR UPDATE",
                "UPDATE named_entities SET authority_state=$2, superseded_by=$3, archived_at=$4 WHERE id=$1 RETURNING id",
                grant.keys(),
            ),
        };

        // Hold the room against retirement through commit. Commons has no spirit row.
        if let Some(operator) = subject {
            sqlx::query(
                "SELECT 1 FROM spirits WHERE room=$1 AND operator_key=$2 AND status=$3 FOR SHARE",
            )
            .bind(owner)
            .bind(operator)
            .bind(SpiritLifecycle::Active.as_str())
            .fetch_one(&mut **tx)
            .await?;
        }

        let mut query = sqlx::query_scalar::<_, String>(lock)
            .bind(id.get())
            .bind(owner);

        if !matches!(self, Self::Design(_)) {
            query = query.bind(subject);
        }

        let state = query.fetch_one(&mut **tx).await?;
        let from =
            RecordAuthority::parse(&state).ok_or(Error::Refused("unknown record authority"))?;
        let (event, archived_at) = if successor.is_some() {
            (AuthorityEvent::Supersede, None)
        } else {
            (AuthorityEvent::Archive, Some(chrono::Utc::now()))
        };
        let (to, receipt) = authority::step(id.get().to_string(), from, event)
            .map_err(|_| Error::Refused("illegal record transition"))?;

        sqlx::query(update)
            .bind(id.get())
            .bind(to.as_str())
            .bind(successor)
            .bind(archived_at)
            .fetch_one(&mut **tx)
            .await?;
        Ok(receipt)
    }
}
