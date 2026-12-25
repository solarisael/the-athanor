use super::*;
use hearth_ids::Rfc3339Timestamp;
use protocol::commands::quests::{
    AcceptanceTally, AttemptEvidence, AttemptHolder, ItemEvidence, ProgressEvidence, QuestEntry,
    QuestEventEntry,
};
use sqlx::{Row, postgres::PgRow};
use std::num::NonZeroU16;

const MAX_ROWS: i64 = 100;

/// Rows with an id above `after`, in id order.
#[derive(Clone, Copy, Debug, Default)]
pub struct Page {
    pub after: Option<PositiveId>,
    pub limit: Option<NonZeroU16>,
}

impl Page {
    fn after(self) -> i64 {
        self.after.map_or(0, PositiveId::get)
    }

    fn rows(self) -> i64 {
        self.limit
            .map_or(MAX_ROWS, |n| i64::from(n.get()).min(MAX_ROWS))
    }
}

// $1 is the reading room. $2 picks an attempt; NULL means the latest claim.
const ENTRIES: &str = "
    SELECT q.quest_id,q.goal_id,q.title,q.slug,q.room,q.state,q.claim_epoch,q.predecessor_id,
           encode(q.acceptance_digest,'hex') AS acceptance_digest,
           a.attempt_id,a.room AS claimant,a.state AS attempt_state,
           t.met,t.rejected,t.not_applicable,t.pending
    FROM docket_visible_quests($1) q
    LEFT JOIN docket_attempts a ON a.quest_id=q.quest_id
        AND (a.attempt_id=$2::bigint OR ($2::bigint IS NULL AND a.claim_epoch=q.claim_epoch))
    CROSS JOIN LATERAL (
        SELECT count(*) FILTER (WHERE v.verdict='met') AS met,
               count(*) FILTER (WHERE v.verdict='rejected') AS rejected,
               count(*) FILTER (WHERE v.verdict='not_applicable') AS not_applicable,
               count(*) FILTER (WHERE v.verdict IS NULL) AS pending
        FROM docket_items i
        LEFT JOIN docket_verdicts v ON v.item_id=i.item_id AND v.attempt_id=a.attempt_id
        WHERE i.quest_id=q.quest_id
    ) t";

fn decode<T, E: std::error::Error + Send + Sync + 'static>(
    parsed: Result<T, E>,
) -> sqlx::Result<T> {
    parsed.map_err(|error| sqlx::Error::Decode(Box::new(error)))
}

fn room(row: &PgRow, column: &str) -> sqlx::Result<Option<RoomKey>> {
    row.try_get::<Option<String>, _>(column)?
        .map(|raw| decode(RoomKey::parse(raw)))
        .transpose()
}

fn digest(row: &PgRow, column: &str) -> sqlx::Result<Option<Sha256Hex>> {
    row.try_get::<Option<String>, _>(column)?
        .map(|raw| decode(Sha256Hex::parse(raw)))
        .transpose()
}

fn state<S: StateAtom>(row: &PgRow, column: &str) -> sqlx::Result<Option<S>> {
    row.try_get::<Option<&str>, _>(column)?
        .map(|raw| decode(atom(raw)))
        .transpose()
}

fn stamp(row: &PgRow, column: &str) -> sqlx::Result<Rfc3339Timestamp> {
    decode(Rfc3339Timestamp::from_utc(row.try_get(column)?))
}

fn present<T>(value: Option<T>) -> sqlx::Result<T> {
    decode(value.ok_or(Error::InvalidState))
}

fn entry(row: PgRow) -> sqlx::Result<QuestEntry> {
    let attempt = row
        .try_get::<Option<i64>, _>("attempt_id")?
        .map(|attempt_id| {
            Ok::<_, sqlx::Error>(AttemptHolder {
                attempt_id,
                room: present(room(&row, "claimant")?)?,
                state: present(state(&row, "attempt_state")?)?,
            })
        })
        .transpose()?;

    Ok(QuestEntry {
        quest_id: row.try_get("quest_id")?,
        goal_id: row.try_get("goal_id")?,
        title: row.try_get("title")?,
        slug: row.try_get("slug")?,
        room: room(&row, "room")?,
        state: present(state(&row, "state")?)?,
        claim_epoch: row.try_get("claim_epoch")?,
        acceptance_digest: digest(&row, "acceptance_digest")?,
        predecessor_id: row.try_get("predecessor_id")?,
        attempt,
        acceptance: AcceptanceTally {
            met: row.try_get("met")?,
            rejected: row.try_get("rejected")?,
            not_applicable: row.try_get("not_applicable")?,
            pending: row.try_get("pending")?,
        },
    })
}

impl Docket<'_> {
    /// Reads never require write credentials. `room` comes from Host authentication.
    /// An empty `states` slice reads every state.
    pub async fn board(
        &self,
        room: &RoomKey,
        states: &[QuestState],
        page: Page,
    ) -> Result<Vec<QuestEntry>, Error> {
        let states: Vec<&str> = states.iter().map(|state| state.as_str()).collect();
        let sql = format!(
            "{ENTRIES} WHERE q.quest_id>$3 AND (cardinality($4::text[])=0 OR q.state=ANY($4))
             ORDER BY q.quest_id LIMIT $5"
        );

        Ok(sqlx::query(&sql)
            .bind(room.as_str())
            .bind(None::<i64>)
            .bind(page.after())
            .bind(states)
            .bind(page.rows())
            .try_map(entry)
            .fetch_all(self.0)
            .await?)
    }

    /// Refuses an attempt that belongs to another quest.
    pub async fn quest(
        &self,
        room: &RoomKey,
        quest: PositiveId,
        attempt: Option<PositiveId>,
    ) -> Result<QuestEntry, Error> {
        let sql = format!(
            "{ENTRIES} WHERE q.quest_id=$3 AND ($2::bigint IS NULL OR a.attempt_id IS NOT NULL)"
        );

        sqlx::query(&sql)
            .bind(room.as_str())
            .bind(attempt.map(PositiveId::get))
            .bind(quest.get())
            .try_map(entry)
            .fetch_optional(self.0)
            .await?
            .ok_or(Error::NotFound)
    }

    pub async fn events(
        &self,
        room: &RoomKey,
        quest: PositiveId,
        page: Page,
    ) -> Result<Vec<QuestEventEntry>, Error> {
        Ok(sqlx::query(
            "SELECT e.event_id,e.previous_state,e.state,e.claim_epoch,e.occurred_at
             FROM docket_events e JOIN docket_visible_quests($2) USING (quest_id)
             WHERE e.quest_id=$1 AND e.event_id>$3 ORDER BY e.event_id LIMIT $4",
        )
        .bind(quest.get())
        .bind(room.as_str())
        .bind(page.after())
        .bind(page.rows())
        .try_map(|row: PgRow| {
            Ok(QuestEventEntry {
                event_id: row.try_get("event_id")?,
                previous_state: state(&row, "previous_state")?,
                state: present(state(&row, "state")?)?,
                claim_epoch: row.try_get("claim_epoch")?,
                occurred_at: stamp(&row, "occurred_at")?,
            })
        })
        .fetch_all(self.0)
        .await?)
    }

    pub async fn attempts(
        &self,
        reader: &RoomKey,
        quest: PositiveId,
        page: Page,
    ) -> Result<Vec<AttemptEvidence>, Error> {
        Ok(sqlx::query(
            "SELECT a.attempt_id,a.room,a.state,a.summary,a.claim_epoch,a.created_at,
                    encode(a.summary_digest,'hex') AS summary_digest
             FROM docket_attempts a JOIN docket_visible_quests($2) USING (quest_id)
             WHERE a.quest_id=$1 AND a.attempt_id>$3 ORDER BY a.attempt_id LIMIT $4",
        )
        .bind(quest.get())
        .bind(reader.as_str())
        .bind(page.after())
        .bind(page.rows())
        .try_map(|row: PgRow| {
            Ok(AttemptEvidence {
                attempt_id: row.try_get("attempt_id")?,
                room: present(room(&row, "room")?)?,
                state: present(state(&row, "state")?)?,
                summary: row.try_get("summary")?,
                summary_digest: digest(&row, "summary_digest")?,
                claim_epoch: row.try_get("claim_epoch")?,
                created_at: stamp(&row, "created_at")?,
            })
        })
        .fetch_all(self.0)
        .await?)
    }

    pub async fn items(
        &self,
        reader: &RoomKey,
        quest: PositiveId,
        attempt: Option<i64>,
        page: Page,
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
        .bind(reader.as_str())
        .bind(attempt)
        .bind(page.after())
        .bind(page.rows())
        .try_map(|row: PgRow| {
            Ok(ItemEvidence {
                item_id: row.try_get("item_id")?,
                criterion: row.try_get("criterion")?,
                reviewer: room(&row, "reviewer")?,
                verdict: state(&row, "verdict")?,
            })
        })
        .fetch_all(self.0)
        .await?)
    }

    /// Progress from every attempt at the quest.
    pub async fn progress_evidence(
        &self,
        room: &RoomKey,
        quest: PositiveId,
        page: Page,
    ) -> Result<Vec<ProgressEvidence>, Error> {
        Ok(sqlx::query(
            "SELECT p.progress_id,p.attempt_id,p.body,p.created_at,
                    encode(p.body_digest,'hex') AS body_digest
             FROM docket_progress p JOIN docket_attempts a USING (attempt_id)
             JOIN docket_visible_quests($2) USING (quest_id)
             WHERE a.quest_id=$1 AND p.progress_id>$3 ORDER BY p.progress_id LIMIT $4",
        )
        .bind(quest.get())
        .bind(room.as_str())
        .bind(page.after())
        .bind(page.rows())
        .try_map(|row: PgRow| {
            Ok(ProgressEvidence {
                progress_id: row.try_get("progress_id")?,
                attempt_id: row.try_get("attempt_id")?,
                body: row.try_get("body")?,
                body_digest: present(digest(&row, "body_digest")?)?,
                created_at: stamp(&row, "created_at")?,
            })
        })
        .fetch_all(self.0)
        .await?)
    }
}
