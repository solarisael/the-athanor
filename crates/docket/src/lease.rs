use super::*;

const LEASE: &str = "15 minutes";

#[derive(sqlx::FromRow)]
pub(super) struct Attempt {
    pub attempt_id: i64,
    pub room: String,
    state: String,
}

impl Attempt {
    pub async fn current(tx: &mut Tx<'_>, quest: &Quest) -> Result<Self, Error> {
        sqlx::query_as(
            "SELECT attempt_id,room,state FROM docket_attempts
             WHERE quest_id=$1 AND claim_epoch=$2 AND state=$3 FOR UPDATE",
        )
        .bind(quest.quest_id)
        .bind(quest.claim_epoch)
        .bind(AttemptState::Active.as_str())
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(Error::StaleLease)
    }

    pub async fn step(self, tx: &mut Tx<'_>, event: AttemptEvent) -> Result<(), Error> {
        let (state, _) = step_attempt(self.attempt_id.to_string(), atom(&self.state)?, event)
            .map_err(|_| Error::InvalidTransition)?;
        sqlx::query("UPDATE docket_attempts SET state=$2,lease_until=NULL WHERE attempt_id=$1")
            .bind(self.attempt_id)
            .bind(state.as_str())
            .execute(&mut **tx)
            .await?;

        Ok(())
    }
}

pub(super) async fn claim(
    tx: &mut Tx<'_>,
    req: &Request<'_>,
    id: PositiveId,
) -> Result<Claim, Error> {
    let mut quest = Quest::lock(tx, id).await?;
    let room = req.actor.room.as_str();
    let session = req.actor.session.as_str();
    let retry = req.retry_key.as_str();

    if quest.room.as_deref().is_some_and(|target| target != room) {
        return Err(Error::Unauthorized);
    }

    let prior = sqlx::query_as::<_, (i64, i64)>(
        "SELECT attempt_id,claim_epoch FROM docket_attempts
         WHERE quest_id=$1 AND room=$2 AND session_id=$3 AND retry_key=$4",
    )
    .bind(id.get())
    .bind(room)
    .bind(session)
    .bind(retry)
    .fetch_optional(&mut **tx)
    .await?;

    if let Some((attempt_id, epoch)) = prior {
        return Ok(Claim {
            attempt_id,
            epoch,
            token: None,
        });
    }

    let goal = plan::Goal::lock(tx, quest.goal_id).await?;
    goal.require_active()?;

    if quest.room.is_some() {
        goal.require_independent_owner(room)?;
    }
    if quest.state()? == QuestState::Claimed {
        expire(tx, &mut quest).await?;
    }

    quest.step(tx, QuestEvent::Claim).await?;
    let (attempt_id, token) = sqlx::query_as::<_, (i64,String)>(
        "WITH fresh AS MATERIALIZED (SELECT encode(gen_random_bytes(32),'hex') AS token),
         attempt AS (
            INSERT INTO docket_attempts (quest_id,room,claim_epoch,session_id,retry_key,lease_digest,lease_until)
            SELECT $1,$2,$3,$4,$5,digest(token,'sha256'),clock_timestamp()+$6::text::interval FROM fresh
            RETURNING attempt_id
         ) SELECT attempt_id,token FROM attempt CROSS JOIN fresh",
    )
    .bind(id.get()).bind(room).bind(quest.claim_epoch).bind(session).bind(retry).bind(LEASE)
    .fetch_one(&mut **tx).await?;

    Ok(Claim {
        attempt_id,
        epoch: quest.claim_epoch,
        token: Some(token),
    })
}

async fn expire(tx: &mut Tx<'_>, quest: &mut Quest) -> Result<Transition, Error> {
    let attempt = Attempt::current(tx, quest).await?;
    let expired: Option<bool> = sqlx::query_scalar(
        "SELECT lease_until<=clock_timestamp() FROM docket_attempts WHERE attempt_id=$1",
    )
    .bind(attempt.attempt_id)
    .fetch_one(&mut **tx)
    .await?;

    if expired != Some(true) {
        return Err(Error::Conflict);
    }

    attempt.step(tx, AttemptEvent::Reclaim).await?;
    quest.step(tx, QuestEvent::LeaseExpired).await
}

#[derive(sqlx::FromRow)]
struct Lease {
    live: bool,
    submitted: bool,
    yielded: bool,
}

// Lock both identities before reading the clock: a wait must not grant extra lease time.
async fn authenticate(
    tx: &mut Tx<'_>,
    quest: &Quest,
    req: &Request<'_>,
    attempt: PositiveId,
) -> Result<Lease, Error> {
    let token = req.lease_token.ok_or(Error::StaleLease)?;

    if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::StaleLease);
    }

    sqlx::query(
        "SELECT FROM docket_attempts WHERE attempt_id=$1 AND quest_id=$2 AND claim_epoch=$3
         AND room=$4 AND session_id=$5 AND docket_digest_matches(lease_digest,$6) FOR UPDATE",
    )
    .bind(attempt.get())
    .bind(quest.quest_id)
    .bind(quest.claim_epoch)
    .bind(req.actor.room.as_str())
    .bind(req.actor.session.as_str())
    .bind(token)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(Error::StaleLease)?;

    Ok(sqlx::query_as(
        "SELECT (state=$2 AND $3 AND lease_until>clock_timestamp()) IS TRUE AS live,
                (submit_key=$4) IS TRUE AS submitted,(yield_key=$4) IS TRUE AS yielded
         FROM docket_attempts WHERE attempt_id=$1",
    )
    .bind(attempt.get())
    .bind(AttemptState::Active.as_str())
    .bind(quest.state()? == QuestState::Claimed)
    .bind(req.retry_key.as_str())
    .fetch_one(&mut **tx)
    .await?)
}

pub(super) async fn submit(
    tx: &mut Tx<'_>,
    req: &Request<'_>,
    id: PositiveId,
    attempt: PositiveId,
    summary: &NonEmptyText<8192>,
) -> Result<Transition, Error> {
    let mut quest = Quest::lock(tx, id).await?;
    let lease = authenticate(tx, &quest, req, attempt).await?;

    if lease.submitted {
        sqlx::query("SELECT FROM docket_attempts WHERE attempt_id=$1 AND summary=$2")
            .bind(attempt.get())
            .bind(summary.as_str())
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(Error::Conflict)?;
        return replay(quest.quest_id, QuestState::Claimed, QuestEvent::Submit);
    }
    if !lease.live {
        return Err(Error::StaleLease);
    }

    // The attempt stays open for independent settlement, but work authority ends here.
    sqlx::query(
        "UPDATE docket_attempts SET summary=$2,submit_key=$3,lease_until=NULL WHERE attempt_id=$1",
    )
    .bind(attempt.get())
    .bind(summary.as_str())
    .bind(req.retry_key.as_str())
    .execute(&mut **tx)
    .await?;
    quest.step(tx, QuestEvent::Submit).await
}

impl Docket<'_> {
    pub async fn progress(
        &self,
        req: &Request<'_>,
        quest_id: PositiveId,
        attempt: PositiveId,
        body: &NonEmptyText<8192>,
    ) -> Result<i64, Error> {
        let mut tx = self.authorize(&req.actor).await?;
        let quest = Quest::lock(&mut tx, quest_id).await?;
        let lease = authenticate(&mut tx, &quest, req, attempt).await?;

        if !lease.live {
            return Err(Error::StaleLease);
        }

        let prior: Option<(i64, bool)> = sqlx::query_as(
            "SELECT progress_id,body=$3 FROM docket_progress WHERE attempt_id=$1 AND retry_key=$2",
        )
        .bind(attempt.get())
        .bind(req.retry_key.as_str())
        .bind(body.as_str())
        .fetch_optional(&mut *tx)
        .await?;

        if let Some((id, same)) = prior {
            return same.then_some(id).ok_or(Error::Conflict);
        }

        sqlx::query("UPDATE docket_attempts SET lease_until=GREATEST(lease_until,clock_timestamp()+$2::text::interval) WHERE attempt_id=$1")
            .bind(attempt.get()).bind(LEASE).execute(&mut *tx).await?;
        let progress = sqlx::query_scalar(
            "INSERT INTO docket_progress (attempt_id,body,retry_key) VALUES ($1,$2,$3) RETURNING progress_id",
        )
        .bind(attempt.get()).bind(body.as_str()).bind(req.retry_key.as_str()).fetch_one(&mut *tx).await?;
        tx.commit().await?;

        Ok(progress)
    }

    pub async fn yield_lease(
        &self,
        req: &Request<'_>,
        quest_id: PositiveId,
        attempt: PositiveId,
    ) -> Result<Transition, Error> {
        let mut tx = self.authorize(&req.actor).await?;
        let mut quest = Quest::lock(&mut tx, quest_id).await?;
        let lease = authenticate(&mut tx, &quest, req, attempt).await?;

        if lease.yielded {
            return replay(quest.quest_id, QuestState::Claimed, QuestEvent::YieldLease);
        }
        if !lease.live {
            return Err(Error::StaleLease);
        }

        sqlx::query("UPDATE docket_attempts SET yield_key=$2 WHERE attempt_id=$1")
            .bind(attempt.get())
            .bind(req.retry_key.as_str())
            .execute(&mut *tx)
            .await?;
        Attempt::current(&mut tx, &quest)
            .await?
            .step(&mut tx, AttemptEvent::YieldLease)
            .await?;
        let transition = quest.step(&mut tx, QuestEvent::YieldLease).await?;
        tx.commit().await?;

        Ok(transition)
    }

    /// The steward can release expired work without manufacturing another claim.
    pub async fn expire_lease(
        &self,
        actor: &Actor<'_>,
        quest_id: PositiveId,
    ) -> Result<Transition, Error> {
        let mut tx = self.authorize(actor).await?;
        let mut quest = Quest::lock(&mut tx, quest_id).await?;
        plan::Goal::lock(&mut tx, quest.goal_id)
            .await?
            .require_owner(actor)?;
        let transition = expire(&mut tx, &mut quest).await?;
        tx.commit().await?;

        Ok(transition)
    }
}
