use super::*;
use hearth_ids::Slug;

#[derive(sqlx::FromRow)]
pub(super) struct Goal {
    status: String,
    owner_room: Option<String>,
    pub recurrent: bool,
}

impl Goal {
    pub async fn lock(tx: &mut Tx<'_>, id: i64) -> Result<Self, Error> {
        sqlx::query_as(
            "SELECT status,owner_room,recurrent FROM docket_goals WHERE goal_id=$1 FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(Error::NotFound)
    }

    pub fn status(&self) -> Result<GoalStatus, Error> {
        atom(&self.status)
    }

    pub fn require_active(&self) -> Result<(), Error> {
        if self.status()? != GoalStatus::Active {
            return Err(Error::InvalidTransition);
        }

        Ok(())
    }

    pub fn require_independent_owner(&self, claimant: &str) -> Result<(), Error> {
        let owner = self.owner_room.as_deref().ok_or(Error::Unauthorized)?;

        if owner == claimant {
            return Err(Error::Unauthorized);
        }

        Ok(())
    }

    pub fn require_owner(&self, actor: &Actor<'_>) -> Result<(), Error> {
        if self.owner_room.as_deref() != Some(actor.room.as_str()) {
            return Err(Error::Unauthorized);
        }
        Ok(())
    }
}

impl Docket<'_> {
    pub async fn draft_goal(
        &self,
        actor: &Actor<'_>,
        slug: &Slug,
        title: &NonEmptyText<240>,
        recurrent: bool,
    ) -> Result<i64, Error> {
        let mut tx = self.authorize(actor).await?;
        let inserted = sqlx::query_scalar(
            "INSERT INTO docket_goals (slug,title,owner_room,recurrent) VALUES ($1,$2,$3,$4)
             ON CONFLICT (slug) DO NOTHING RETURNING goal_id",
        )
        .bind(slug.as_str())
        .bind(title.as_str())
        .bind(actor.room.as_str())
        .bind(recurrent)
        .fetch_optional(&mut *tx)
        .await?;

        let id = match inserted {
            Some(id) => id,
            None => sqlx::query_scalar(
                "SELECT goal_id FROM docket_goals WHERE slug=$1 AND title=$2 AND owner_room=$3 AND recurrent=$4",
            )
            .bind(slug.as_str())
            .bind(title.as_str())
            .bind(actor.room.as_str())
            .bind(recurrent)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(Error::Conflict)?,
        };
        tx.commit().await?;
        Ok(id)
    }

    pub async fn transition_goal(
        &self,
        actor: &Actor<'_>,
        goal_id: PositiveId,
        event: GoalEvent,
    ) -> Result<Transition, Error> {
        let mut tx = self.authorize(actor).await?;
        let goal = Goal::lock(&mut tx, goal_id.get()).await?;
        goal.require_owner(actor)?;
        let from = goal.status()?;
        let (status, transition) = match step_goal(goal_id.get().to_string(), from, event) {
            Ok(change) => change,
            Err(_) => {
                // Goal edges are one-way; a recorded edge can only have fired once.
                let history: Vec<(String, String)> = sqlx::query_as(
                    "SELECT previous_state,state FROM docket_events
                     WHERE goal_id=$1 AND quest_id IS NULL AND previous_state IS NOT NULL",
                )
                .bind(goal_id.get())
                .fetch_all(&mut *tx)
                .await?;

                for (prior, target) in history {
                    if let Ok((_, receipt)) =
                        step_goal(goal_id.get().to_string(), atom(&prior)?, event)
                        && receipt.to == target
                    {
                        return Ok(receipt);
                    }
                }

                return Err(Error::InvalidTransition);
            }
        };
        sqlx::query("UPDATE docket_goals SET status=$2 WHERE goal_id=$1")
            .bind(goal_id.get())
            .bind(status.as_str())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(transition)
    }

    /// Only the goal owner may restrict or clear the audience before offering.
    pub async fn target_draft(
        &self,
        actor: &Actor<'_>,
        quest_id: PositiveId,
        room: Option<&RoomKey>,
    ) -> Result<(), Error> {
        let mut tx = self.authorize(actor).await?;
        let quest = Quest::lock(&mut tx, quest_id).await?;
        Goal::lock(&mut tx, quest.goal_id)
            .await?
            .require_owner(actor)?;

        if quest.state()? != QuestState::Draft {
            return Err(Error::InvalidTransition);
        }

        sqlx::query("UPDATE docket_quests SET room=$2 WHERE quest_id=$1
            AND ($2 IS NULL OR EXISTS (SELECT FROM spirits WHERE room=$2 AND status='active' FOR SHARE))
            RETURNING quest_id")
            .bind(quest_id.get())
            .bind(room.map(RoomKey::as_str))
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(Error::NotFound)?;
        tx.commit().await?;

        Ok(())
    }

    pub async fn offer(
        &self,
        actor: &Actor<'_>,
        quest_id: PositiveId,
        criteria: &[NonEmptyText<2048>],
    ) -> Result<(Transition, Vec<i64>), Error> {
        let mut tx = self.authorize(actor).await?;
        let mut quest = Quest::lock(&mut tx, quest_id).await?;
        let goal = Goal::lock(&mut tx, quest.goal_id).await?;
        goal.require_owner(actor)?;

        if criteria.is_empty() {
            return Err(Error::MissingAcceptance);
        }

        let criteria: Vec<&str> = criteria.iter().map(NonEmptyText::as_str).collect();

        if quest.state()? != QuestState::Draft {
            let ids = sqlx::query_scalar(
                "SELECT array_agg(item_id ORDER BY item_id) FROM docket_items WHERE quest_id=$1
                 HAVING array_agg(criterion ORDER BY item_id)=$2",
            )
            .bind(quest.quest_id)
            .bind(criteria)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(Error::Conflict)?;

            return Ok((
                replay(quest.quest_id, QuestState::Draft, QuestEvent::Offer)?,
                ids,
            ));
        }

        goal.require_active()?;

        if quest.room.as_deref() == Some(actor.room.as_str()) {
            return Err(Error::Unauthorized);
        }

        let ids = sqlx::query_scalar(
            "WITH items AS (
                INSERT INTO docket_items (quest_id,criterion)
                SELECT $1,criterion FROM unnest($2::text[]) WITH ORDINALITY AS c(criterion,position)
                ORDER BY position RETURNING item_id
             ) SELECT item_id FROM items ORDER BY item_id",
        )
        .bind(quest_id.get())
        .bind(criteria)
        .fetch_all(&mut *tx)
        .await?;
        let transition = quest.step(&mut tx, QuestEvent::Offer).await?;
        tx.commit().await?;
        Ok((transition, ids))
    }

    pub async fn reoffer(
        &self,
        actor: &Actor<'_>,
        quest_id: PositiveId,
    ) -> Result<Transition, Error> {
        let mut tx = self.authorize(actor).await?;
        let mut quest = Quest::lock(&mut tx, quest_id).await?;
        let goal = Goal::lock(&mut tx, quest.goal_id).await?;
        goal.require_owner(actor)?;

        if quest.state()? == QuestState::Offered {
            let reoffered: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT FROM docket_events WHERE quest_id=$1 AND claim_epoch=$2 AND previous_state=$3 AND state=$4)",
            )
            .bind(quest.quest_id)
            .bind(quest.claim_epoch)
            .bind(QuestState::Refused.as_str())
            .bind(QuestState::Offered.as_str())
            .fetch_one(&mut *tx)
            .await?;

            if reoffered {
                return replay(quest.quest_id, QuestState::Refused, QuestEvent::Reoffer);
            }
        }

        goal.require_active()?;
        let transition = quest.step(&mut tx, QuestEvent::Reoffer).await?;
        tx.commit().await?;
        Ok(transition)
    }
}

pub(super) async fn post(
    tx: &mut Tx<'_>,
    req: &Request<'_>,
    id: PositiveId,
    slug: &Slug,
    title: &NonEmptyText<240>,
) -> Result<i64, Error> {
    let goal = Goal::lock(tx, id.get()).await?;
    goal.require_owner(&req.actor)?;

    let session = req.actor.session.as_str();
    let key = req.retry_key.as_str();
    let prior: Option<i64> = sqlx::query_scalar(
        "SELECT quest_id FROM docket_quests WHERE goal_id=$1 AND mint_session=$2 AND mint_key=$3
         AND slug=$4 AND title=$5",
    )
    .bind(id.get())
    .bind(session)
    .bind(key)
    .bind(slug.as_str())
    .bind(title.as_str())
    .fetch_optional(&mut **tx)
    .await?;

    if let Some(quest_id) = prior {
        return Ok(quest_id);
    }
    if matches!(goal.status()?, GoalStatus::Archived | GoalStatus::Completed) {
        return Err(Error::InvalidTransition);
    }

    sqlx::query_scalar(
        "INSERT INTO docket_quests (goal_id,slug,title,mint_session,mint_key)
         VALUES ($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING RETURNING quest_id",
    )
    .bind(id.get())
    .bind(slug.as_str())
    .bind(title.as_str())
    .bind(session)
    .bind(key)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(Error::Conflict)
}

pub(super) async fn abandon(
    tx: &mut Tx<'_>,
    actor: &Actor<'_>,
    id: PositiveId,
    reason: &NonEmptyText<512>,
) -> Result<Transition, Error> {
    let mut quest = Quest::lock(tx, id).await?;
    Goal::lock(tx, quest.goal_id).await?.require_owner(actor)?;

    if quest.state()? == QuestState::Abandoned {
        let prior: String = sqlx::query_scalar(
            "SELECT e.previous_state FROM docket_events e JOIN docket_quests q USING (quest_id)
             WHERE e.quest_id=$1 AND e.state=$2 AND q.abandon_reason=$3",
        )
        .bind(quest.quest_id)
        .bind(QuestState::Abandoned.as_str())
        .bind(reason.as_str())
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(Error::Conflict)?;

        return replay(quest.quest_id, atom(&prior)?, QuestEvent::Abandon);
    }

    if quest.state()? == QuestState::Claimed {
        lease::Attempt::current(tx, &quest)
            .await?
            .step(tx, AttemptEvent::YieldLease)
            .await?;
    }

    sqlx::query("UPDATE docket_quests SET abandon_reason=$2 WHERE quest_id=$1")
        .bind(id.get())
        .bind(reason.as_str())
        .execute(&mut **tx)
        .await?;
    quest.step(tx, QuestEvent::Abandon).await
}
