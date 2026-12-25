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

    fn require_owner(&self, actor: &Actor<'_>) -> Result<(), Error> {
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
        let id = sqlx::query_scalar("INSERT INTO docket_goals (slug,title,owner_room,recurrent) VALUES ($1,$2,$3,$4) RETURNING goal_id")
            .bind(slug.as_str()).bind(title.as_str()).bind(actor.room.as_str()).bind(recurrent).fetch_one(&mut *tx).await?;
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
        let (status, transition) = step_goal(goal_id.get().to_string(), goal.status()?, event)
            .map_err(|_| Error::InvalidTransition)?;
        sqlx::query("UPDATE docket_goals SET status=$2 WHERE goal_id=$1")
            .bind(goal_id.get())
            .bind(status.as_str())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(transition)
    }

    pub async fn offer(
        &self,
        actor: &Actor<'_>,
        quest_id: PositiveId,
        criteria: &[NonEmptyText<2048>],
    ) -> Result<(Transition, Vec<i64>), Error> {
        let mut tx = self.authorize(actor).await?;
        let mut quest = Quest::lock(&mut tx, quest_id).await?;
        Goal::lock(&mut tx, quest.goal_id)
            .await?
            .require_owner(actor)?;

        if criteria.is_empty() {
            return Err(Error::MissingAcceptance);
        }

        let transition = quest.step(&mut tx, QuestEvent::Offer).await?;
        let criteria: Vec<&str> = criteria.iter().map(NonEmptyText::as_str).collect();
        let ids = sqlx::query_scalar("INSERT INTO docket_items (quest_id,criterion) SELECT $1,criterion FROM unnest($2::text[]) AS criterion RETURNING item_id")
            .bind(quest_id.get()).bind(criteria).fetch_all(&mut *tx).await?;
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
        Goal::lock(&mut tx, quest.goal_id)
            .await?
            .require_owner(actor)?;
        let transition = quest.step(&mut tx, QuestEvent::Reoffer).await?;
        tx.commit().await?;
        Ok(transition)
    }
}

pub(super) async fn post(
    tx: &mut Tx<'_>,
    actor: &Actor<'_>,
    id: PositiveId,
    slug: &Slug,
    title: &NonEmptyText<240>,
) -> Result<i64, Error> {
    Goal::lock(tx, id.get()).await?.require_owner(actor)?;
    let inserted = sqlx::query_scalar("INSERT INTO docket_quests (goal_id,slug,title) VALUES ($1,$2,$3) ON CONFLICT (slug) DO NOTHING RETURNING quest_id")
        .bind(id.get()).bind(slug.as_str()).bind(title.as_str()).fetch_optional(&mut **tx).await?;

    if let Some(quest_id) = inserted {
        return Ok(quest_id);
    }

    sqlx::query_scalar("SELECT quest_id FROM docket_quests WHERE goal_id=$1 AND slug=$2 AND title=$3 AND predecessor_id IS NULL")
        .bind(id.get()).bind(slug.as_str()).bind(title.as_str()).fetch_optional(&mut **tx).await?.ok_or(Error::Conflict)
}

pub(super) async fn abandon(
    tx: &mut Tx<'_>,
    actor: &Actor<'_>,
    id: PositiveId,
    reason: &NonEmptyText<512>,
) -> Result<Transition, Error> {
    let mut quest = Quest::lock(tx, id).await?;
    Goal::lock(tx, quest.goal_id).await?.require_owner(actor)?;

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
