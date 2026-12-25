use super::*;
use hearth_ids::Slug;
use sqlx::{Row, postgres::PgRow};

fn value<T: TryFrom<String>>(raw: String) -> sqlx::Result<T> {
    T::try_from(raw).map_err(|_| sqlx::Error::Decode(Box::new(Error::InvalidState)))
}

fn state<T: StateAtom>(raw: &str) -> sqlx::Result<T> {
    atom(raw).map_err(|err| sqlx::Error::Decode(Box::new(err)))
}

#[derive(Debug)]
pub struct QuestEntry {
    pub quest_id: i64,
    pub goal_id: i64,
    pub title: NonEmptyText<240>,
    pub slug: Slug,
    pub room: Option<RoomKey>,
    pub state: QuestState,
    pub claim_epoch: i64,
    pub acceptance_digest: Option<Sha256Hex>,
    pub predecessor_id: Option<i64>,
}

#[derive(Debug)]
pub struct AttemptEvidence {
    pub attempt_id: i64,
    pub room: RoomKey,
    pub state: AttemptState,
    pub summary: Option<NonEmptyText<8192>>,
    pub summary_digest: Option<Sha256Hex>,
    pub claim_epoch: Option<i64>,
}

#[derive(Debug)]
pub struct ItemEvidence {
    pub item_id: i64,
    pub criterion: NonEmptyText<2048>,
    pub reviewer: Option<RoomKey>,
    pub verdict: Option<AcceptanceVerdict>,
}

#[derive(Debug)]
pub struct ProgressEvidence {
    pub progress_id: i64,
    pub body: NonEmptyText<8192>,
    pub body_digest: Sha256Hex,
}

#[derive(Debug)]
pub struct QuestEventEntry {
    pub event_id: i64,
    pub previous_state: Option<QuestState>,
    pub state: QuestState,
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
        Ok(sqlx::query(
            "SELECT quest_id,goal_id,title,slug,room,state,claim_epoch,predecessor_id,
                    encode(acceptance_digest,'hex') AS acceptance_digest
             FROM docket_visible_quests($1) WHERE quest_id>$2 ORDER BY quest_id LIMIT $3",
        )
        .bind(room.as_str())
        .bind(after.map_or(0, PositiveId::get))
        .bind(PAGE)
        .try_map(|r: PgRow| {
            Ok(QuestEntry {
                quest_id: r.try_get("quest_id")?,
                goal_id: r.try_get("goal_id")?,
                title: value(r.try_get("title")?)?,
                slug: value(r.try_get("slug")?)?,
                room: r
                    .try_get::<Option<String>, _>("room")?
                    .map(value)
                    .transpose()?,
                state: state(r.try_get("state")?)?,
                claim_epoch: r.try_get("claim_epoch")?,
                predecessor_id: r.try_get("predecessor_id")?,
                acceptance_digest: r
                    .try_get::<Option<String>, _>("acceptance_digest")?
                    .map(value)
                    .transpose()?,
            })
        })
        .fetch_all(self.0)
        .await?)
    }

    pub async fn events(
        &self,
        room: &RoomKey,
        quest: PositiveId,
        after: Option<PositiveId>,
    ) -> Result<Vec<QuestEventEntry>, Error> {
        Ok(sqlx::query(
            "SELECT e.event_id,e.previous_state,e.state,e.claim_epoch
             FROM docket_events e JOIN docket_visible_quests($2) USING (quest_id)
             WHERE e.quest_id=$1 AND e.event_id>$3 ORDER BY e.event_id LIMIT $4",
        )
        .bind(quest.get())
        .bind(room.as_str())
        .bind(after.map_or(0, PositiveId::get))
        .bind(PAGE)
        .try_map(|r: PgRow| {
            Ok(QuestEventEntry {
                event_id: r.try_get("event_id")?,
                previous_state: r
                    .try_get::<Option<&str>, _>("previous_state")?
                    .map(state)
                    .transpose()?,
                state: state(r.try_get("state")?)?,
                claim_epoch: r.try_get("claim_epoch")?,
            })
        })
        .fetch_all(self.0)
        .await?)
    }

    pub async fn attempts(
        &self,
        room: &RoomKey,
        quest: PositiveId,
        after: Option<PositiveId>,
    ) -> Result<Vec<AttemptEvidence>, Error> {
        Ok(sqlx::query(
            "SELECT a.attempt_id,a.room,a.state,a.summary,a.claim_epoch,encode(a.summary_digest,'hex') AS summary_digest
             FROM docket_attempts a JOIN docket_visible_quests($2) USING (quest_id)
             WHERE a.quest_id=$1 AND a.attempt_id>$3 ORDER BY a.attempt_id LIMIT $4",
        )
        .bind(quest.get()).bind(room.as_str()).bind(after.map_or(0, PositiveId::get)).bind(PAGE)
        .try_map(|r: PgRow| Ok(AttemptEvidence {
            attempt_id: r.try_get("attempt_id")?,
            room: value(r.try_get("room")?)?,
            state: state(r.try_get("state")?)?,
            summary: r.try_get::<Option<String>, _>("summary")?.map(value).transpose()?,
            summary_digest: r.try_get::<Option<String>, _>("summary_digest")?.map(value).transpose()?,
            claim_epoch: r.try_get("claim_epoch")?,
        }))
        .fetch_all(self.0).await?)
    }

    pub async fn items(
        &self,
        room: &RoomKey,
        quest: PositiveId,
        attempt: Option<PositiveId>,
        after: Option<PositiveId>,
    ) -> Result<Vec<ItemEvidence>, Error> {
        Ok(sqlx::query(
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
        .try_map(|r: PgRow| {
            Ok(ItemEvidence {
                item_id: r.try_get("item_id")?,
                criterion: value(r.try_get("criterion")?)?,
                reviewer: r
                    .try_get::<Option<String>, _>("reviewer")?
                    .map(value)
                    .transpose()?,
                verdict: r
                    .try_get::<Option<&str>, _>("verdict")?
                    .map(state)
                    .transpose()?,
            })
        })
        .fetch_all(self.0)
        .await?)
    }

    pub async fn progress_evidence(
        &self,
        room: &RoomKey,
        attempt: PositiveId,
        after: Option<PositiveId>,
    ) -> Result<Vec<ProgressEvidence>, Error> {
        Ok(sqlx::query(
            "SELECT p.progress_id,p.body,encode(p.body_digest,'hex') AS body_digest
             FROM docket_progress p JOIN docket_attempts a USING (attempt_id)
             JOIN docket_visible_quests($2) USING (quest_id)
             WHERE p.attempt_id=$1 AND p.progress_id>$3 ORDER BY p.progress_id LIMIT $4",
        )
        .bind(attempt.get())
        .bind(room.as_str())
        .bind(after.map_or(0, PositiveId::get))
        .bind(PAGE)
        .try_map(|r: PgRow| {
            Ok(ProgressEvidence {
                progress_id: r.try_get("progress_id")?,
                body: value(r.try_get("body")?)?,
                body_digest: value(r.try_get("body_digest")?)?,
            })
        })
        .fetch_all(self.0)
        .await?)
    }
}
