use super::*;

#[derive(Debug, sqlx::FromRow)]
pub struct QuestEntry {
    pub quest_id: i64,
    pub goal_id: i64,
    pub title: String,
    pub slug: String,
    pub state: String,
    pub claim_epoch: i64,
    pub acceptance_digest: Option<String>,
    pub predecessor_id: Option<i64>,
}

#[derive(Debug, sqlx::FromRow)]
pub struct AttemptEvidence {
    pub attempt_id: i64,
    pub room: String,
    pub state: String,
    pub summary: Option<String>,
    pub summary_digest: Option<String>,
    pub claim_epoch: Option<i64>,
}

#[derive(Debug, sqlx::FromRow)]
pub struct ItemEvidence {
    pub item_id: i64,
    pub criterion: String,
    pub reviewer: Option<String>,
    pub verdict: Option<String>,
}

#[derive(Debug, sqlx::FromRow)]
pub struct ProgressEvidence {
    pub progress_id: i64,
    pub body: String,
    pub body_digest: String,
}

#[derive(Debug, sqlx::FromRow)]
pub struct QuestEventEntry {
    pub event_id: i64,
    pub previous_state: Option<String>,
    pub state: String,
    pub claim_epoch: i64,
}

const PAGE: i64 = 100;

impl Docket<'_> {
    /// Reads never require write credentials. `room` comes from Host authentication.
    pub async fn board(
        &self,
        room: &RoomKey,
        after: Option<PositiveId>,
    ) -> Result<Vec<QuestEntry>, Error> {
        Ok(sqlx::query_as(
            "SELECT quest_id,goal_id,title,slug,state,claim_epoch,predecessor_id,
                    encode(acceptance_digest,'hex') AS acceptance_digest
             FROM docket_visible_quests($1) WHERE quest_id>$2 ORDER BY quest_id LIMIT $3",
        )
        .bind(room.as_str())
        .bind(after.map_or(0, PositiveId::get))
        .bind(PAGE)
        .fetch_all(self.0)
        .await?)
    }

    pub async fn events(
        &self,
        room: &RoomKey,
        quest: PositiveId,
        after: Option<PositiveId>,
    ) -> Result<Vec<QuestEventEntry>, Error> {
        Ok(sqlx::query_as(
            "SELECT e.event_id,e.previous_state,e.state,e.claim_epoch
             FROM docket_events e JOIN docket_visible_quests($2) USING (quest_id)
             WHERE e.quest_id=$1 AND e.event_id>$3 ORDER BY e.event_id LIMIT $4",
        )
        .bind(quest.get())
        .bind(room.as_str())
        .bind(after.map_or(0, PositiveId::get))
        .bind(PAGE)
        .fetch_all(self.0)
        .await?)
    }

    pub async fn attempts(
        &self,
        room: &RoomKey,
        quest: PositiveId,
        after: Option<PositiveId>,
    ) -> Result<Vec<AttemptEvidence>, Error> {
        Ok(sqlx::query_as(
            "SELECT a.attempt_id,a.room,a.state,a.summary,a.claim_epoch,encode(a.summary_digest,'hex') AS summary_digest
             FROM docket_attempts a JOIN docket_visible_quests($2) USING (quest_id)
             WHERE a.quest_id=$1 AND a.attempt_id>$3 ORDER BY a.attempt_id LIMIT $4",
        )
        .bind(quest.get()).bind(room.as_str()).bind(after.map_or(0, PositiveId::get)).bind(PAGE).fetch_all(self.0).await?)
    }

    pub async fn items(
        &self,
        room: &RoomKey,
        quest: PositiveId,
        attempt: Option<PositiveId>,
        after: Option<PositiveId>,
    ) -> Result<Vec<ItemEvidence>, Error> {
        Ok(sqlx::query_as(
            "SELECT i.item_id,i.criterion,v.reviewer,v.verdict
             FROM docket_items i JOIN docket_visible_quests($2) USING (quest_id)
             LEFT JOIN docket_verdicts v ON v.item_id=i.item_id AND v.attempt_id=$3
             WHERE i.quest_id=$1 AND i.item_id>$4 AND ($3 IS NULL OR EXISTS (
                SELECT FROM docket_attempts WHERE attempt_id=$3 AND quest_id=$1
             )) ORDER BY i.item_id LIMIT $5",
        )
        .bind(quest.get())
        .bind(room.as_str())
        .bind(attempt.map(PositiveId::get))
        .bind(after.map_or(0, PositiveId::get))
        .bind(PAGE)
        .fetch_all(self.0)
        .await?)
    }

    pub async fn progress_evidence(
        &self,
        room: &RoomKey,
        attempt: PositiveId,
        after: Option<PositiveId>,
    ) -> Result<Vec<ProgressEvidence>, Error> {
        Ok(sqlx::query_as(
            "SELECT p.progress_id,p.body,encode(p.body_digest,'hex') AS body_digest
             FROM docket_progress p JOIN docket_attempts a USING (attempt_id)
             JOIN docket_visible_quests($2) USING (quest_id)
             WHERE p.attempt_id=$1 AND p.progress_id>$3 ORDER BY p.progress_id LIMIT $4",
        )
        .bind(attempt.get())
        .bind(room.as_str())
        .bind(after.map_or(0, PositiveId::get))
        .bind(PAGE)
        .fetch_all(self.0)
        .await?)
    }
}
