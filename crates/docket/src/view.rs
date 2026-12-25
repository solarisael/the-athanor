use super::*;

#[derive(Debug, sqlx::FromRow)]
pub struct QuestEntry {
    pub quest_id: i64,
    pub goal_id: i64,
    pub title: String,
    pub slug: String,
    pub state: String,
    pub claim_epoch: i64,
}

#[derive(Debug, sqlx::FromRow)]
pub struct AttemptEvidence {
    pub attempt_id: i64,
    pub room: String,
    pub state: String,
    pub summary: Option<String>,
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
            "SELECT q.quest_id,q.goal_id,q.title,q.slug,q.state,q.claim_epoch FROM docket_quests q
            JOIN docket_goals g USING (goal_id) WHERE q.quest_id>$2
              AND (g.owner_room=$1 OR (q.state<>$3 AND (q.room IS NULL OR q.room=$1)))
            ORDER BY q.quest_id LIMIT $4",
        )
        .bind(room.as_str())
        .bind(after.map_or(0, PositiveId::get))
        .bind(QuestState::Draft.as_str())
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
        Ok(sqlx::query_as("SELECT a.attempt_id,a.room,a.state,a.summary FROM docket_attempts a
            JOIN docket_quests q USING (quest_id) JOIN docket_goals g USING (goal_id)
            WHERE a.quest_id=$1 AND a.attempt_id>$3 AND (g.owner_room=$2 OR q.room IS NULL OR q.room=$2)
            ORDER BY a.attempt_id LIMIT $4")
            .bind(quest.get()).bind(room.as_str()).bind(after.map_or(0,PositiveId::get)).bind(PAGE)
            .fetch_all(self.0).await?)
    }

    pub async fn items(
        &self,
        room: &RoomKey,
        quest: PositiveId,
        attempt: Option<PositiveId>,
        after: Option<PositiveId>,
    ) -> Result<Vec<ItemEvidence>, Error> {
        Ok(sqlx::query_as("SELECT i.item_id,i.criterion,v.reviewer,v.verdict FROM docket_items i
            JOIN docket_quests q USING (quest_id) JOIN docket_goals g USING (goal_id)
            LEFT JOIN docket_verdicts v ON v.item_id=i.item_id AND v.attempt_id=$3
            WHERE i.quest_id=$1 AND i.item_id>$4 AND (g.owner_room=$2 OR q.room IS NULL OR q.room=$2)
            ORDER BY i.item_id LIMIT $5")
            .bind(quest.get()).bind(room.as_str()).bind(attempt.map(PositiveId::get)).bind(after.map_or(0,PositiveId::get)).bind(PAGE)
            .fetch_all(self.0).await?)
    }

    pub async fn progress_evidence(
        &self,
        room: &RoomKey,
        attempt: PositiveId,
        after: Option<PositiveId>,
    ) -> Result<Vec<ProgressEvidence>, Error> {
        Ok(sqlx::query_as("SELECT p.progress_id,p.body FROM docket_progress p JOIN docket_attempts a USING (attempt_id)
            JOIN docket_quests q USING (quest_id) JOIN docket_goals g USING (goal_id)
            WHERE a.attempt_id=$1 AND p.progress_id>$3 AND (g.owner_room=$2 OR q.room IS NULL OR q.room=$2)
            ORDER BY p.progress_id LIMIT $4")
            .bind(attempt.get()).bind(room.as_str()).bind(after.map_or(0,PositiveId::get)).bind(PAGE)
            .fetch_all(self.0).await?)
    }
}
