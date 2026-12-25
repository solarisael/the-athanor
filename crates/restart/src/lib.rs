//! PostgreSQL owns the intent; Hearth decides every state change. The Host owns
//! process supervision and supplies authenticated identities, never wire claims.

use chrono::{DateTime, Utc};
use hearth::machines::{
    StateAtom,
    restart::{self, RestartEvent as Event, RestartState as State},
};
use hearth_ids::{NonEmptyText, RoomKey};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

const REQUEST_SECONDS: i32 = 300;
const EXIT_SECONDS: i32 = 60;
const LAUNCH_SECONDS: i32 = 120;
const ATTEMPT_LIMIT: i32 = 2;

#[derive(Debug)]
pub enum Error {
    Database(sqlx::Error),
    Unauthorized,
    Missing,
    IllegalTransition,
    InvalidStoredState,
    Deadline,
    WorkspaceBusy,
    Storm,
    StaleAttempt,
}

impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Database(_) => f.write_str("restart database operation failed"),
            other => write!(f, "restart refused: {other:?}"),
        }
    }
}
impl std::error::Error for Error {}

/// Exact Host-authenticated scope; a session ID alone does not identify a process.
#[derive(Clone, Copy)]
pub struct Session<'a> {
    pub room: &'a RoomKey,
    pub workspace: &'a NonEmptyText<4096>,
    pub session: &'a NonEmptyText<256>,
    pub instance: &'a NonEmptyText<256>,
}

#[derive(Clone, Copy)]
pub struct Keeper<'a> {
    pub workspace: &'a NonEmptyText<4096>,
    pub capability: &'a str,
}

#[derive(Clone, Copy)]
pub struct Lease<'a> {
    pub keeper: Keeper<'a>,
    pub epoch: i64,
    pub token: &'a str,
}

#[derive(Clone, Copy)]
pub enum Move<'a> {
    Arm {
        caller: Session<'a>,
        capability: &'a str,
    },
    Claim(Keeper<'a>),
    Relaunch {
        lease: Lease<'a>,
        previous_attempt: i32,
    },
    Verify {
        caller: Session<'a>,
        capability: &'a str,
        epoch: i64,
        attempt: i32,
        proof: &'a str,
    },
    Cancel {
        caller: Session<'a>,
        capability: &'a str,
    },
    /// Attempt zero covers a claim that has not launched yet.
    Fail {
        lease: Lease<'a>,
        attempt: i32,
    },
    Expire(Keeper<'a>),
}

pub struct Receipt {
    pub state: State,
    pub claim_epoch: i64,
    pub attempt: i32,
    pub deadline: DateTime<Utc>,
}

/// Only the committed claim or launch returns its bearer. Never log this value.
pub enum Issued {
    None,
    Lease(String),
    SuccessorProof(String),
}

pub struct Outcome {
    pub receipt: Receipt,
    pub issued: Issued,
}

#[derive(sqlx::FromRow)]
struct Intent {
    state: String,
    claim_epoch: i64,
    relaunch_attempt: i32,
    deadline_at: DateTime<Utc>,
}

impl Intent {
    fn receipt(self) -> Result<Receipt, Error> {
        Ok(Receipt {
            state: State::parse(&self.state).ok_or(Error::InvalidStoredState)?,
            claim_epoch: self.claim_epoch,
            attempt: self.relaunch_attempt,
            deadline: self.deadline_at,
        })
    }
}

/// Apply after schema_v1, before importing or creating any restart intents.
pub async fn install(pool: &PgPool) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::raw_sql(include_str!("../sql/install.sql"))
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

/// Create one intent in the workspace. The trusted command ID makes exact replay
/// safe even after completion; a reused ID with a different request is refused.
pub async fn request(
    pool: &PgPool,
    id: Uuid,
    caller: Session<'_>,
    capability: &str,
    reason: &NonEmptyText<512>,
    resume: bool,
) -> Result<Receipt, Error> {
    let mut tx = pool.begin().await?;
    // Take the same lock as advance before checking credentials or the clock.
    // The partial unique index arbitrates concurrent requests for an empty slot.
    let live: Option<(Uuid, String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT intent_id, state, deadline_at FROM restart_intents
         WHERE workspace=$1 AND state IN ('requested','exiting','claimed','relaunching')
           AND (intent_id=$2 OR NOT EXISTS (SELECT 1 FROM restart_intents WHERE intent_id=$2))
         FOR UPDATE",
    )
    .bind(caller.workspace.as_str())
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;

    require_capability(&mut tx, caller.room.as_str(), "request", capability).await?;

    if let Some((incumbent, state, deadline)) = live {
        let now = locked_clock(&mut tx).await?;

        if now >= deadline {
            let state = State::parse(&state).ok_or(Error::InvalidStoredState)?;
            let expired = step(incumbent, state, Event::Expire)?;
            persist(&mut tx, incumbent, None, expired, now).await?;
        }
    }
    sqlx::query("INSERT INTO restart_intents
        (intent_id, room, reason, workspace, requester_session, requester_instance, resume, deadline_at, created_at)
        VALUES ($1,$2,$3,$4,$5,$6,$7,clock_timestamp()+make_interval(secs => $8::int),clock_timestamp())
        ON CONFLICT DO NOTHING")
        .bind(id).bind(caller.room.as_str()).bind(reason.as_str()).bind(caller.workspace.as_str())
        .bind(caller.session.as_str()).bind(caller.instance.as_str()).bind(resume).bind(REQUEST_SECONDS)
        .execute(&mut *tx).await?;
    let receipt = sqlx::query_as::<_, Intent>(
        "SELECT state, claim_epoch, relaunch_attempt, deadline_at
        FROM restart_intents WHERE intent_id=$1 AND room=$2 AND reason=$3 AND workspace=$4
           AND requester_session=$5 AND requester_instance=$6 AND resume=$7 FOR UPDATE",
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
    Ok(receipt)
}

/// Read without returning any capability, lease, proof or session identity.
pub async fn status(
    pool: &PgPool,
    id: Uuid,
    workspace: &NonEmptyText<4096>,
) -> Result<Receipt, Error> {
    sqlx::query_as::<_, Intent>(
        "SELECT state, claim_epoch, relaunch_attempt, deadline_at
        FROM restart_intents WHERE intent_id=$1 AND workspace=$2",
    )
    .bind(id)
    .bind(workspace.as_str())
    .fetch_optional(pool)
    .await?
    .ok_or(Error::Missing)?
    .receipt()
}

/// Commit the authorized move and its audit row together. Cancellation before
/// commit rolls back; after commit the caller must reconcile using status.
pub async fn advance(pool: &PgPool, id: Uuid, action: Move<'_>) -> Result<Outcome, Error> {
    let mut tx = pool.begin().await?;
    let row = sqlx::query_as::<_, Intent>(
        "SELECT state, claim_epoch, relaunch_attempt, deadline_at
        FROM restart_intents WHERE intent_id=$1 AND workspace=$2 FOR UPDATE",
    )
    .bind(id)
    .bind(action.workspace())
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(Error::Missing)?;
    authorize(&mut tx, id, action).await?;

    let now = locked_clock(&mut tx).await?;
    let receipt = row.receipt()?;
    let next = next_state(id, &receipt, action, now)?;
    if next == State::Exiting {
        refuse_storm(&mut tx, action.workspace(), now).await?;
    }

    let successor = match action {
        Move::Verify { caller, .. } => Some(caller),
        _ => None,
    };
    let outcome = persist(&mut tx, id, successor, next, now).await?;
    tx.commit().await?;
    Ok(outcome)
}

// Transaction time and a clock sampled inside the locking SELECT can both
// precede a wait that outlasts the entire verification window.
async fn locked_clock(conn: &mut PgConnection) -> Result<DateTime<Utc>, sqlx::Error> {
    sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(conn)
        .await
}

impl Move<'_> {
    fn workspace(&self) -> &str {
        match self {
            Self::Arm { caller, .. }
            | Self::Cancel { caller, .. }
            | Self::Verify { caller, .. } => caller.workspace.as_str(),
            Self::Claim(keeper) | Self::Expire(keeper) => keeper.workspace.as_str(),
            Self::Relaunch { lease, .. } | Self::Fail { lease, .. } => {
                lease.keeper.workspace.as_str()
            }
        }
    }
}

fn next_state(
    id: Uuid,
    row: &Receipt,
    action: Move<'_>,
    now: DateTime<Utc>,
) -> Result<State, Error> {
    let lapsed = now >= row.deadline;
    let event = match action {
        Move::Expire(_) if lapsed => Event::Expire,
        Move::Expire(_) => return Err(Error::Deadline),
        _ if lapsed => return Err(Error::Deadline),
        Move::Fail { attempt, .. } if attempt != row.attempt => return Err(Error::StaleAttempt),
        Move::Fail { .. } | Move::Cancel { .. } => Event::Fail,
        Move::Arm { .. } => Event::ArmExit,
        Move::Claim(_) => Event::KeeperClaim,
        Move::Verify { .. } => Event::VerifySuccessor,
        Move::Relaunch {
            previous_attempt, ..
        } => return relaunch_state(id, row, previous_attempt),
    };
    step(id, row.state, event)
}

fn relaunch_state(id: Uuid, row: &Receipt, previous_attempt: i32) -> Result<State, Error> {
    if row.attempt != previous_attempt {
        return Err(Error::StaleAttempt);
    }
    if row.state != State::Relaunching {
        return step(id, row.state, Event::BeginRelaunch);
    }
    if row.attempt >= ATTEMPT_LIMIT {
        return step(id, row.state, Event::Fail);
    }

    // The elected keeper renews proof for a new attempt, not a new state edge.
    Ok(State::Relaunching)
}

fn step(id: Uuid, state: State, event: Event) -> Result<State, Error> {
    restart::step(id.to_string(), state, event)
        .map(|(next, _)| next)
        .map_err(|_| Error::IllegalTransition)
}

async fn refuse_storm(
    conn: &mut PgConnection,
    workspace: &str,
    now: DateTime<Utc>,
) -> Result<(), Error> {
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM restart_intent_events e
        JOIN restart_intents i USING (intent_id)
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

async fn authorize(conn: &mut PgConnection, id: Uuid, action: Move<'_>) -> Result<(), Error> {
    match action {
        Move::Claim(keeper) | Move::Expire(keeper) => {
            require_capability(conn, keeper.workspace.as_str(), "keeper", keeper.capability).await
        }
        Move::Relaunch { lease, .. } | Move::Fail { lease, .. } => {
            require_capability(
                conn,
                lease.keeper.workspace.as_str(),
                "keeper",
                lease.keeper.capability,
            )
            .await?;
            let valid: bool = sqlx::query_scalar("SELECT coalesce(claim_epoch=$2 AND lease_hash=sha256(convert_to($3,'UTF8')), false)
                FROM restart_intents WHERE intent_id=$1")
                .bind(id).bind(lease.epoch).bind(lease.token).fetch_one(conn).await?;
            authorized(valid)
        }
        Move::Arm { caller, capability } | Move::Cancel { caller, capability } => {
            require_capability(conn, caller.room.as_str(), "exit", capability).await?;
            let valid: bool = sqlx::query_scalar(
                "SELECT room=$2 AND requester_session=$3 AND requester_instance=$4
                AND state IN ('requested','exiting') FROM restart_intents WHERE intent_id=$1",
            )
            .bind(id)
            .bind(caller.room.as_str())
            .bind(caller.session.as_str())
            .bind(caller.instance.as_str())
            .fetch_one(conn)
            .await?;
            authorized(valid)
        }
        Move::Verify {
            caller,
            capability,
            epoch,
            attempt,
            proof,
        } => {
            require_capability(conn, caller.room.as_str(), "verify", capability).await?;
            let valid: bool = sqlx::query_scalar(
                "SELECT coalesce(room=$2 AND ((requester_session=$3)=resume)
                AND requester_instance<>$4 AND claim_epoch=$5 AND relaunch_attempt=$6
                AND successor_proof_hash=sha256(convert_to($7,'UTF8')), false)
                FROM restart_intents WHERE intent_id=$1",
            )
            .bind(id)
            .bind(caller.room.as_str())
            .bind(caller.session.as_str())
            .bind(caller.instance.as_str())
            .bind(epoch)
            .bind(attempt)
            .bind(proof)
            .fetch_one(conn)
            .await?;
            authorized(valid)
        }
    }
}

async fn require_capability(
    conn: &mut PgConnection,
    principal: &str,
    operation: &str,
    token: &str,
) -> Result<(), Error> {
    if token.trim().is_empty() || token.chars().count() > 256 {
        return Err(Error::Unauthorized);
    }

    // Keep retirement or a rename from racing a checked room capability.
    if operation != "keeper" {
        let active: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM spirits
            WHERE room=$1 AND status='active' FOR SHARE)",
        )
        .bind(principal)
        .fetch_one(&mut *conn)
        .await?;
        authorized(active)?;
    }
    let valid = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM restart_capabilities
        WHERE principal=$1 AND operation=$2 AND digest=sha256(convert_to($3,'UTF8')) FOR SHARE)",
    )
    .bind(principal)
    .bind(operation)
    .bind(token)
    .fetch_one(conn)
    .await?;
    authorized(valid)
}

fn authorized(valid: bool) -> Result<(), Error> {
    if valid {
        Ok(())
    } else {
        Err(Error::Unauthorized)
    }
}

async fn persist(
    conn: &mut PgConnection,
    id: Uuid,
    successor: Option<Session<'_>>,
    next: State,
    now: DateTime<Utc>,
) -> Result<Outcome, Error> {
    let mint = matches!(next, State::Claimed | State::Relaunching);
    let token: Option<String> = if mint {
        Some(
            sqlx::query_scalar("SELECT encode(gen_random_bytes(32),'hex')")
                .fetch_one(&mut *conn)
                .await?,
        )
    } else {
        None
    };
    let seconds = match next {
        State::Exiting => Some(EXIT_SECONDS),
        State::Claimed | State::Relaunching => Some(LAUNCH_SECONDS),
        _ => None,
    };
    let row = sqlx::query_as::<_, Intent>(
        "UPDATE restart_intents SET state=$2,
        claim_epoch=claim_epoch+($2='claimed')::int,
        relaunch_attempt=relaunch_attempt+($2='relaunching')::int,
        deadline_at=coalesce($3::timestamptz+make_interval(secs => $4::int),deadline_at),
        lease_hash=CASE $2 WHEN 'claimed' THEN sha256(convert_to($5,'UTF8'))
                            WHEN 'relaunching' THEN lease_hash END,
        successor_proof_hash=CASE WHEN $2='relaunching' THEN sha256(convert_to($5,'UTF8')) END,
           successor_session=$6, successor_instance=$7
         WHERE intent_id=$1 AND ($2='expired')=(deadline_at <= clock_timestamp())
        RETURNING state, claim_epoch, relaunch_attempt, deadline_at",
    )
    .bind(id)
    .bind(next.as_str())
    .bind(now)
    .bind(seconds)
    .bind(token.as_deref())
    .bind(successor.map(|caller| caller.session.as_str()))
    .bind(successor.map(|caller| caller.instance.as_str()))
    .fetch_optional(conn)
    .await?
    .ok_or(Error::Deadline)?;
    let issued = match (next, token) {
        (State::Claimed, Some(token)) => Issued::Lease(token),
        (State::Relaunching, Some(token)) => Issued::SuccessorProof(token),
        _ => Issued::None,
    };
    Ok(Outcome {
        receipt: row.receipt()?,
        issued,
    })
}
