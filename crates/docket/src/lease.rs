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
        sqlx::query_as("SELECT attempt_id,room,state FROM docket_attempts WHERE quest_id=$1 AND claim_epoch=$2 AND state=$3 FOR UPDATE")
            .bind(quest.quest_id).bind(quest.claim_epoch).bind(AttemptState::Active.as_str())
            .fetch_optional(&mut **tx).await?.ok_or(Error::StaleLease)
    }

    pub async fn step(&self, tx: &mut Tx<'_>, event: AttemptEvent) -> Result<(), Error> {
        let (state, _) = step_attempt(self.attempt_id.to_string(), atom(&self.state)?, event)
            .map_err(|_| Error::InvalidTransition)?;
        sqlx::query("UPDATE docket_attempts SET state=$2 WHERE attempt_id=$1")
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

    let prior: Option<(i64,i64)> = sqlx::query_as("SELECT attempt_id,claim_epoch FROM docket_attempts WHERE quest_id=$1 AND room=$2 AND session_id=$3 AND retry_key=$4")
        .bind(id.get()).bind(room).bind(session).bind(retry).fetch_optional(&mut **tx).await?;

    if let Some((attempt_id, epoch)) = prior {
        return Ok(Claim {
            attempt_id,
            epoch,
            token: None,
        });
    }
    if quest.state()? == QuestState::Claimed {
        expire(tx, &mut quest).await?;
    }

    quest.step(tx, QuestEvent::Claim).await?;
    let (attempt_id, token) = sqlx::query_as::<_, (i64,String)>(
        "WITH fresh AS MATERIALIZED (SELECT encode(gen_random_bytes(32),'hex') AS token),
         attempt AS (INSERT INTO docket_attempts (quest_id,room,claim_epoch,session_id,retry_key,lease_digest,lease_until)
           SELECT $1,$2,$3,$4,$5,digest(token,'sha256'),clock_timestamp()+$6::text::interval FROM fresh RETURNING attempt_id)
         SELECT attempt_id,token FROM attempt CROSS JOIN fresh",
    ).bind(id.get()).bind(room).bind(quest.claim_epoch).bind(session).bind(retry).bind(LEASE)
        .fetch_one(&mut **tx).await?;

    Ok(Claim {
        attempt_id,
        epoch: quest.claim_epoch,
        token: Some(token),
    })
}

pub(super) async fn expire(tx: &mut Tx<'_>, quest: &mut Quest) -> Result<Transition, Error> {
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

async fn live_attempt(
    tx: &mut Tx<'_>,
    quest: &Quest,
    req: &Request<'_>,
    attempt: PositiveId,
) -> Result<(), Error> {
    let token = req.lease_token.ok_or(Error::StaleLease)?;
    if quest.state()? != QuestState::Claimed
        || token.len() != 64
        || !token.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(Error::StaleLease);
    }

    let live: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM docket_attempts WHERE attempt_id=$1 AND quest_id=$2 AND claim_epoch=$3
        AND room=$4 AND session_id=$5 AND state=$6 AND lease_until>clock_timestamp() AND docket_digest_matches(lease_digest,$7))")
        .bind(attempt.get()).bind(quest.quest_id).bind(quest.claim_epoch).bind(req.actor.room.as_str())
        .bind(req.actor.session.as_str()).bind(AttemptState::Active.as_str()).bind(token).fetch_one(&mut **tx).await?;

    if !live {
        return Err(Error::StaleLease);
    }

    Ok(())
}

pub(super) async fn submit(
    tx: &mut Tx<'_>,
    req: &Request<'_>,
    id: PositiveId,
    attempt: PositiveId,
    summary: &NonEmptyText<8192>,
) -> Result<Transition, Error> {
    let mut quest = Quest::lock(tx, id).await?;
    live_attempt(tx, &quest, req, attempt).await?;
    sqlx::query("UPDATE docket_attempts SET summary=$2 WHERE attempt_id=$1")
        .bind(attempt.get())
        .bind(summary.as_str())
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
        live_attempt(&mut tx, &quest, req, attempt).await?;
        sqlx::query("UPDATE docket_attempts SET lease_until=GREATEST(lease_until,clock_timestamp()+$2::text::interval) WHERE attempt_id=$1")
            .bind(attempt.get()).bind(LEASE).execute(&mut *tx).await?;
        let progress = sqlx::query_scalar(
            "INSERT INTO docket_progress (attempt_id,body) VALUES ($1,$2) RETURNING progress_id",
        )
        .bind(attempt.get())
        .bind(body.as_str())
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(progress)
    }

    pub async fn yield_lease(
        &self,
        req: &Request<'_>,
        quest_id: PositiveId,
        attempt_id: PositiveId,
    ) -> Result<Transition, Error> {
        let mut tx = self.authorize(&req.actor).await?;
        let mut quest = Quest::lock(&mut tx, quest_id).await?;
        live_attempt(&mut tx, &quest, req, attempt_id).await?;
        Attempt::current(&mut tx, &quest)
            .await?
            .step(&mut tx, AttemptEvent::YieldLease)
            .await?;
        let transition = quest.step(&mut tx, QuestEvent::YieldLease).await?;
        tx.commit().await?;
        Ok(transition)
    }
}
