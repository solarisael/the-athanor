//! Transactional Docket. Host supplies the authenticated room and session; the
//! store verifies the separate room capability on every write.

mod lease;
mod plan;
mod review;
mod view;

pub use view::{AttemptEvidence, ItemEvidence, ProgressEvidence, QuestEntry, QuestEventEntry};

use hearth::machines::{StateAtom, Transition, docket::*};
use hearth_ids::{NonEmptyText, PositiveId, RoomKey, Sha256Hex};
use protocol::commands::planes::DocketAction;
use sqlx::{PgPool, Postgres, Transaction};

pub struct Actor<'a> {
    pub room: &'a RoomKey,
    pub session: &'a NonEmptyText<256>,
    pub capability: &'a NonEmptyText<256>,
}

/// Credentials supplied by Host, never serialized into the command or ledger.
pub struct Request<'a> {
    pub actor: Actor<'a>,
    pub retry_key: &'a NonEmptyText<256>,
    pub lease_token: Option<&'a Sha256Hex>,
    pub review_attempt: Option<PositiveId>,
}

#[derive(Debug)]
pub enum Error {
    Database(sqlx::Error),
    Unauthorized,
    NotFound,
    InvalidTransition,
    InvalidState,
    StaleLease,
    Conflict,
    MissingAcceptance,
}

impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Database(_) => f.write_str("Docket database operation failed"),
            other => write!(f, "Docket refused: {other:?}"),
        }
    }
}
impl std::error::Error for Error {}

#[derive(Debug)]
pub enum Receipt {
    Posted(i64),
    Claimed(Claim),
    Submitted(Transition),
    Reviewed {
        transition: Option<Transition>,
        successor: Option<i64>,
    },
    Abandoned(Transition),
}

/// A replay recovers the attempt identity, never the original bearer secret.
pub struct Claim {
    pub attempt_id: i64,
    pub epoch: i64,
    token: Option<Sha256Hex>,
}

impl Claim {
    pub fn lease_token(&self) -> Option<&Sha256Hex> {
        self.token.as_ref()
    }
}

impl std::fmt::Debug for Claim {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Claim")
            .field("attempt_id", &self.attempt_id)
            .field("epoch", &self.epoch)
            .finish_non_exhaustive()
    }
}

pub async fn install(pool: &PgPool) -> Result<(), Error> {
    let mut tx = pool.begin().await?;
    sqlx::raw_sql(include_str!("../sql/install.sql"))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Trusted bootstrap door; the Host must restrict this to operator provisioning.
pub async fn provision_capability(
    pool: &PgPool,
    room: &RoomKey,
    digest: &hearth_ids::Sha256Hex,
) -> Result<(), Error> {
    sqlx::query("INSERT INTO docket_capabilities (room,digest) VALUES ($1,decode($2,'hex')) ON CONFLICT (room) DO UPDATE SET digest=EXCLUDED.digest")
        .bind(room.as_str()).bind(digest.as_str()).execute(pool).await?;
    Ok(())
}

pub struct Docket<'a>(&'a PgPool);

// Keep fresh edges with the transaction, not the receipt: a retry can recover
// a receipt without moving any state, and a single claim can reclaim a lease.
struct Tx<'a> {
    inner: Transaction<'a, Postgres>,
    changes: Vec<Transition>,
}

impl std::ops::Deref for Tx<'_> {
    type Target = sqlx::PgConnection;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl std::ops::DerefMut for Tx<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

impl Tx<'_> {
    async fn commit(self) -> Result<Vec<Transition>, Error> {
        self.inner.commit().await?;
        Ok(self.changes)
    }
}

impl<'a> Docket<'a> {
    pub fn new(pool: &'a PgPool) -> Self {
        Self(pool)
    }

    pub async fn execute(
        &self,
        req: &Request<'_>,
        action: &DocketAction,
    ) -> Result<Receipt, Error> {
        Ok(self.execute_with_transitions(req, action).await?.0)
    }

    /// Return only newly committed edges, in execution order, for the Host's Insula sink.
    pub async fn execute_with_transitions(
        &self,
        req: &Request<'_>,
        action: &DocketAction,
    ) -> Result<(Receipt, Vec<Transition>), Error> {
        let mut tx = self.authorize(&req.actor).await?;
        let result = match action {
            DocketAction::PostQuest {
                goal_id,
                slug,
                title,
            } => Receipt::Posted(plan::post(&mut tx, req, *goal_id, slug, title).await?),
            DocketAction::Claim { quest_id } => {
                Receipt::Claimed(lease::claim(&mut tx, req, *quest_id).await?)
            }
            DocketAction::Submit {
                quest_id,
                attempt_id,
                summary,
            } => Receipt::Submitted(
                lease::submit(&mut tx, req, *quest_id, *attempt_id, summary).await?,
            ),
            DocketAction::SettleItem {
                quest_id,
                item_id,
                verdict,
            } => review::settle(&mut tx, req, *quest_id, *item_id, *verdict).await?,
            DocketAction::Abandon { quest_id, reason } => {
                Receipt::Abandoned(plan::abandon(&mut tx, &req.actor, *quest_id, reason).await?)
            }
        };
        let changes = tx.commit().await?;
        Ok((result, changes))
    }

    async fn authorize(&self, actor: &Actor<'_>) -> Result<Tx<'_>, Error> {
        let mut tx = self.0.begin().await?;
        let authorized: Option<bool> = sqlx::query_scalar(
            "SELECT docket_digest_matches(c.digest,$2) FROM docket_capabilities c
             JOIN spirits s ON s.room=c.room WHERE c.room=$1 AND s.status='active' FOR SHARE OF c,s",
        ).bind(actor.room.as_str()).bind(actor.capability.as_str()).fetch_optional(&mut *tx).await?;

        if authorized != Some(true) {
            return Err(Error::Unauthorized);
        }

        Ok(Tx {
            inner: tx,
            changes: Vec::new(),
        })
    }
}

#[derive(sqlx::FromRow)]
struct Quest {
    quest_id: i64,
    goal_id: i64,
    room: Option<String>,
    state: String,
    claim_epoch: i64,
}

impl Quest {
    async fn lock(tx: &mut Tx<'_>, id: PositiveId) -> Result<Self, Error> {
        sqlx::query_as("SELECT quest_id, goal_id, room, state, claim_epoch FROM docket_quests WHERE quest_id=$1 FOR UPDATE")
            .bind(id.get()).fetch_optional(&mut **tx).await?.ok_or(Error::NotFound)
    }

    fn state(&self) -> Result<QuestState, Error> {
        atom(&self.state)
    }

    async fn step(&mut self, tx: &mut Tx<'_>, event: QuestEvent) -> Result<Transition, Error> {
        let (state, transition) = step_quest(self.quest_id.to_string(), self.state()?, event)
            .map_err(|_| Error::InvalidTransition)?;

        let increment = if event == QuestEvent::Claim { 1_i64 } else { 0 };
        self.claim_epoch = sqlx::query_scalar(
            "UPDATE docket_quests SET state=$2, claim_epoch=claim_epoch+$3,
                acceptance_digest=CASE WHEN $4 THEN docket_policy_digest(quest_id) ELSE acceptance_digest END
             WHERE quest_id=$1 RETURNING claim_epoch",
        )
        .bind(self.quest_id)
        .bind(state.as_str())
        .bind(increment)
        .bind(event == QuestEvent::Offer)
        .fetch_one(&mut **tx)
        .await?;
        self.state = state.as_str().to_owned();
        tx.changes.push(transition.clone());
        Ok(transition)
    }
}

fn replay(id: i64, from: QuestState, event: QuestEvent) -> Result<Transition, Error> {
    step_quest(id.to_string(), from, event)
        .map(|(_, transition)| transition)
        .map_err(|_| Error::InvalidState)
}

fn atom<S: StateAtom>(value: &str) -> Result<S, Error> {
    S::parse(value).ok_or(Error::InvalidState)
}
