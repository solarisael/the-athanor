use crate::{
    Error, Issued, Move, Outcome, Receipt, Session, State,
    auth::{authorize, require_capability},
    state::{Change, next_state, step},
};
use chrono::{DateTime, Utc};
use hearth::{StateAtom, machines::restart::RestartEvent as Event};
use hearth_ids::NonEmptyText;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

const REQUEST_SECONDS: i32 = 300;
const EXIT_SECONDS: i64 = 60;
const LAUNCH_SECONDS: i64 = 120;

fn live_states() -> [&'static str; 4] {
    [
        State::Requested,
        State::Exiting,
        State::Claimed,
        State::Relaunching,
    ]
    .map(|state| state.as_str())
}

#[derive(sqlx::FromRow)]
struct Intent {
    intent_id: Uuid,
    state: String,
    claim_epoch: i64,
    relaunch_attempt: i32,
    deadline_at: DateTime<Utc>,
}

impl Intent {
    fn receipt(self) -> Result<Receipt, Error> {
        Ok(Receipt {
            intent_id: self.intent_id,
            state: State::parse(&self.state).ok_or(Error::InvalidStoredState)?,
            claim_epoch: self.claim_epoch,
            attempt: self.relaunch_attempt,
            deadline: self.deadline_at,
            transition: None,
        })
    }
}

/// Install after schema_v1. Unbound v1 rows remain historical only.
pub async fn install(pool: &PgPool) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::raw_sql(include_str!("../sql/install.sql"))
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

/// The workspace index arbitrates concurrent creation. Only an exact replay may reuse an ID.
pub async fn request(
    pool: &PgPool,
    id: Uuid,
    caller: Session<'_>,
    capability: &str,
    reason: &NonEmptyText<512>,
    resume: bool,
) -> Result<Receipt, Error> {
    let mut tx = pool.begin().await?;
    let live=sqlx::query_as::<_,Intent>("SELECT intent_id,state,claim_epoch,relaunch_attempt,deadline_at
        FROM restart_intents WHERE workspace=$1 AND state=ANY($2)
        AND (intent_id=$3 OR NOT EXISTS (SELECT FROM restart_intents WHERE intent_id=$3)) FOR UPDATE")
        .bind(caller.workspace.as_str()).bind(live_states()).bind(id).fetch_optional(&mut *tx).await?;
    require_capability(&mut tx, caller.room.as_str(), "request", capability).await?;
    let mut transition = None;

    if let Some(row) = live {
        let occupant = row.receipt()?;
        let now = locked_clock(&mut tx).await?;

        if now >= occupant.deadline {
            let expired = step(occupant.intent_id, occupant.state, Event::Expire)?;
            transition = persist(&mut tx, occupant, None, expired, now)
                .await?
                .receipt
                .transition;
        }
    }

    sqlx::query("INSERT INTO restart_intents (intent_id,room,reason,workspace,requester_session,requester_instance,resume,state,deadline_at,created_at)
        VALUES ($1,$2,$3,$4,$5,$6,$7,$8,clock_timestamp()+make_interval(secs => $9::int),clock_timestamp()) ON CONFLICT DO NOTHING")
        .bind(id).bind(caller.room.as_str()).bind(reason.as_str()).bind(caller.workspace.as_str())
        .bind(caller.session.as_str()).bind(caller.instance.as_str()).bind(resume)
        .bind(State::Requested.as_str()).bind(REQUEST_SECONDS).execute(&mut *tx).await?;
    let mut receipt = sqlx::query_as::<_, Intent>(
        "SELECT intent_id,state,claim_epoch,relaunch_attempt,deadline_at FROM restart_intents
        WHERE intent_id=$1 AND room=$2 AND reason=$3 AND workspace=$4 AND requester_session=$5
        AND requester_instance=$6 AND resume=$7 FOR UPDATE",
    )
    .bind(id)
    .bind(caller.room.as_str())
    .bind(reason.as_str())
    .bind(caller.workspace.as_str())
    .bind(caller.session.as_str())
    .bind(caller.instance.as_str())
    .bind(resume)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(Error::WorkspaceBusy)?
    .receipt()?;
    tx.commit().await?;
    receipt.transition = transition;

    Ok(receipt)
}

/// Includes overdue occupants so a keeper can expire them without knowing the ID.
pub async fn active_for_workspace(
    pool: &PgPool,
    workspace: &NonEmptyText<4096>,
) -> Result<Option<Receipt>, Error> {
    sqlx::query_as::<_, Intent>(
        "SELECT intent_id,state,claim_epoch,relaunch_attempt,deadline_at FROM restart_intents
        WHERE workspace=$1 AND state=ANY($2)",
    )
    .bind(workspace.as_str())
    .bind(live_states())
    .fetch_optional(pool)
    .await?
    .map(Intent::receipt)
    .transpose()
}

pub async fn status(
    pool: &PgPool,
    id: Uuid,
    workspace: &NonEmptyText<4096>,
) -> Result<Receipt, Error> {
    sqlx::query_as::<_, Intent>(
        "SELECT intent_id,state,claim_epoch,relaunch_attempt,deadline_at FROM restart_intents
        WHERE intent_id=$1 AND workspace=$2",
    )
    .bind(id)
    .bind(workspace.as_str())
    .fetch_optional(pool)
    .await?
    .ok_or(Error::Missing)?
    .receipt()
}

/// Check the exact requester's exit capability and deadline without arming the exit.
pub async fn preflight(
    pool: &PgPool,
    id: Uuid,
    caller: Session<'_>,
    capability: &str,
) -> Result<Receipt, Error> {
    let mut tx = pool.begin().await?;
    let (receipt, now) = authorized_intent(&mut tx, id, Move::Arm { caller, capability }).await?;

    if now >= receipt.deadline {
        return Err(Error::Deadline);
    }
    if receipt.state == State::Requested {
        refuse_storm(&mut tx, caller.workspace.as_str(), now).await?;
    }

    tx.commit().await?;
    Ok(receipt)
}

/// Commit the move and audit row together. Reconcile a lost response through status.
pub async fn advance(pool: &PgPool, id: Uuid, action: Move<'_>) -> Result<Outcome, Error> {
    let mut tx = pool.begin().await?;
    let (receipt, now) = authorized_intent(&mut tx, id, action).await?;
    let next = next_state(&receipt, action, now)?;

    if next.state == State::Exiting {
        refuse_storm(&mut tx, action.workspace(), now).await?;
    }

    let outcome = persist(&mut tx, receipt, Some(action), next, now).await?;
    tx.commit().await?;

    Ok(outcome)
}

async fn authorized_intent(
    conn: &mut PgConnection,
    id: Uuid,
    action: Move<'_>,
) -> Result<(Receipt, DateTime<Utc>), Error> {
    let row = sqlx::query_as::<_, Intent>(
        "SELECT state, claim_epoch, intent_id, relaunch_attempt, deadline_at FROM restart_intents
        WHERE intent_id=$1 AND workspace=$2 FOR UPDATE",
    )
    .bind(id)
    .bind(action.workspace())
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(Error::Missing)?;
    authorize(conn, id, action).await?;

    Ok((row.receipt()?, locked_clock(conn).await?))
}

// A clock sampled inside the locking SELECT can precede a wait longer than the deadline.
async fn locked_clock(conn: &mut PgConnection) -> Result<DateTime<Utc>, sqlx::Error> {
    sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(conn)
        .await
}

async fn refuse_storm(
    conn: &mut PgConnection,
    workspace: &str,
    now: DateTime<Utc>,
) -> Result<(), Error> {
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM restart_intent_events e JOIN restart_intents i USING (intent_id)
        WHERE i.workspace=$1 AND e.state=$2 AND e.recorded_at >= $3 - interval '1 hour'",
    )
    .bind(workspace)
    .bind(State::Exiting.as_str())
    .bind(now)
    .fetch_one(conn)
    .await?;

    if count >= 3 {
        return Err(Error::Storm);
    }

    Ok(())
}

async fn mint(conn: &mut PgConnection) -> Result<String, sqlx::Error> {
    sqlx::query_scalar("SELECT encode(gen_random_bytes(32),'hex')")
        .fetch_one(conn)
        .await
}

async fn persist(
    conn: &mut PgConnection,
    mut receipt: Receipt,
    action: Option<Move<'_>>,
    next: Change,
    now: DateTime<Utc>,
) -> Result<Outcome, Error> {
    let mut issued = Issued::None;
    let mut lease = None;
    let mut proof = None;
    let mut successor = None;
    let mut instance = None;

    match (next.state, action) {
        (State::Claimed, _) => {
            receipt.claim_epoch += 1;
            receipt.deadline = now + chrono::Duration::seconds(LAUNCH_SECONDS);
            issued = Issued::Lease(mint(conn).await?);
            if let Issued::Lease(token) = &issued {
                lease = Some(token.as_str());
            }
        }
        (State::Relaunching, Some(Move::Relaunch { lease: owner, .. })) => {
            receipt.attempt += 1;
            receipt.deadline = now + chrono::Duration::seconds(LAUNCH_SECONDS);
            lease = Some(owner.token);
            issued = Issued::SuccessorProof(mint(conn).await?);
            if let Issued::SuccessorProof(token) = &issued {
                proof = Some(token.as_str());
            }
        }
        (State::Verified, Some(Move::Verify { caller, .. })) => {
            successor = Some(caller.session.as_str());
            instance = Some(caller.instance.as_str());
        }
        (State::Exiting, _) => receipt.deadline = now + chrono::Duration::seconds(EXIT_SECONDS),
        _ => {}
    }

    let result=sqlx::query("UPDATE restart_intents SET state=$2,claim_epoch=$3,relaunch_attempt=$4,deadline_at=$5,
        lease_hash=sha256(convert_to($6,'UTF8')),successor_proof_hash=sha256(convert_to($7,'UTF8')),
        successor_session=$8,successor_instance=$9 WHERE intent_id=$1 AND $10=(deadline_at<=clock_timestamp())")
        .bind(receipt.intent_id).bind(next.state.as_str()).bind(receipt.claim_epoch).bind(receipt.attempt)
        .bind(receipt.deadline).bind(lease).bind(proof).bind(successor).bind(instance).bind(next.state==State::Expired)
        .execute(conn).await?;

    if result.rows_affected() != 1 {
        return Err(Error::Deadline);
    }

    receipt.state = next.state;
    receipt.transition = next.transition;
    Ok(Outcome { receipt, issued })
}
