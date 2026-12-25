use crate::{Error, ThreadKey, lock_memories};
use akasha::Actor;
use hearth_ids::{NonEmptyText, PositiveId};
use serde::Serialize;
use sqlx::{PgPool, Postgres, Transaction};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Left {
    pub memory_id: i64,
    pub title: String,
    pub was_member: bool,
    /// The predecessor the successors now continue, when the caller can read it.
    pub relinked_to: Option<i64>,
    /// The readable successors this call moved off the memory.
    pub relinked_successors: Vec<i64>,
}

/// Archive memberships of one thread and close the chain behind them.
/// A repeat call succeeds and reports `was_member: false`.
pub async fn leave(
    pool: &PgPool,
    actor: &Actor,
    thread: &ThreadKey,
    memories: &[PositiveId],
    reason: &NonEmptyText<500>,
) -> Result<Vec<Left>, Error> {
    let mut tx = pool.begin().await?;
    let rows = lock_memories(&mut tx, actor, memories).await?;

    // Joins and link inserts take this same row, so the chain holds still until commit.
    let thread_id: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM memory_threads WHERE room=$1 AND thread_key=$2 FOR NO KEY UPDATE",
    )
    .bind(actor.room.as_str())
    .bind(thread.as_str())
    .fetch_optional(&mut *tx)
    .await?;

    let mut left = Vec::with_capacity(rows.len());
    for (memory_id, title) in rows {
        let member = archive(&mut tx, actor, thread_id, memory_id, reason).await?;
        let (relinked_to, relinked_successors) = match member {
            Some(member) => detach(&mut tx, actor, member).await?,
            None => (None, Vec::new()),
        };
        left.push(Left {
            memory_id,
            title,
            was_member: member.is_some(),
            relinked_to,
            relinked_successors,
        });
    }
    tx.commit().await?;

    Ok(left)
}

/// Record the membership with its links and references as they stand. Returns the member ID.
async fn archive(
    tx: &mut Transaction<'_, Postgres>,
    actor: &Actor,
    thread_id: Option<i64>,
    memory_id: i64,
    reason: &NonEmptyText<500>,
) -> Result<Option<i64>, Error> {
    let member = sqlx::query_scalar(
        "INSERT INTO memory_thread_archive(
             member_id,thread_id,memory_id,joined_at,previous_memory_id,next_memory_ids,refs,
             archived_by,reason)
         SELECT member.id, member.thread_id, member.memory_id, member.created_at,
                (SELECT previous.memory_id
                 FROM memory_thread_links link
                 JOIN memory_thread_members previous ON previous.id = link.previous_member_id
                 WHERE link.thread_id = $1 AND link.next_member_id = member.id),
                ARRAY(SELECT next.memory_id
                      FROM memory_thread_links link
                      JOIN memory_thread_members next ON next.id = link.next_member_id
                      WHERE link.thread_id = $1 AND link.previous_member_id = member.id
                      ORDER BY next.id),
                (SELECT coalesce(jsonb_agg(to_jsonb(ref) - 'member_id' ORDER BY ref.id), '[]')
                 FROM memory_thread_refs ref WHERE ref.member_id = member.id),
                $3, $4
         FROM memory_thread_members member
         WHERE member.thread_id = $1 AND member.memory_id = $2
         RETURNING member_id",
    )
    .bind(thread_id)
    .bind(memory_id)
    .bind(actor.operator.as_str())
    .bind(reason.as_str())
    .fetch_optional(&mut **tx)
    .await?;

    Ok(member)
}

/// Remove an archived member and return the neighbors the caller can read.
async fn detach(
    tx: &mut Transaction<'_, Postgres>,
    actor: &Actor,
    member: i64,
) -> Result<(Option<i64>, Vec<i64>), Error> {
    // Successors move first: the delete cascades every link that still names the member.
    // Without a predecessor nothing moves, and the successors become first members.
    sqlx::query(
        "UPDATE memory_thread_links link SET previous_member_id = incoming.previous_member_id
         FROM memory_thread_links incoming
         WHERE incoming.next_member_id = $1 AND link.previous_member_id = $1
           AND link.thread_id = incoming.thread_id",
    )
    .bind(member)
    .execute(&mut **tx)
    .await?;
    sqlx::query("DELETE FROM memory_thread_members WHERE id = $1")
        .bind(member)
        .execute(&mut **tx)
        .await?;

    let neighbors = sqlx::query_as(
        "WITH readable AS (
             SELECT m.id FROM memory_thread_archive gone
             JOIN memories m ON m.id = gone.previous_memory_id OR m.id = ANY(gone.next_memory_ids)
             WHERE gone.member_id = $1
               AND (m.operator_key IS NULL
                    OR akasha_visible($2, m.operator_key, m.scope, m.min_elevation))
         )
         SELECT (SELECT id FROM readable WHERE id = gone.previous_memory_id),
                ARRAY(SELECT id FROM readable WHERE id = ANY(gone.next_memory_ids) ORDER BY id)
         FROM memory_thread_archive gone WHERE gone.member_id = $1",
    )
    .bind(member)
    .bind(actor.operator.as_str())
    .fetch_one(&mut **tx)
    .await?;

    Ok(neighbors)
}
