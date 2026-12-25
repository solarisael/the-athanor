use crate::{Error, ThreadKey, lock_memories};
use akasha::Actor;
use hearth::{StateAtom, machines::authority::RecordAuthority};
use hearth_ids::PositiveId;
use serde::Serialize;
use sqlx::{PgPool, Postgres, Transaction};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Joined {
    pub memory_id: i64,
    pub title: String,
    pub already_member: bool,
    /// The predecessor this call linked. Absent for a first member or an existing link.
    pub linked_after: Option<i64>,
}

/// Add memories to one thread, creating the thread on first use. One bad ID refuses the call.
pub async fn join(
    pool: &PgPool,
    actor: &Actor,
    thread: &ThreadKey,
    memories: &[PositiveId],
) -> Result<Vec<Joined>, Error> {
    let mut tx = pool.begin().await?;
    let rows = lock_memories(&mut tx, actor, memories).await?;
    let ids: Vec<i64> = rows.iter().map(|(id, _)| *id).collect();

    // The no-op update returns an existing row and holds it, so one join runs per thread.
    let thread_id: i64 = sqlx::query_scalar(
        "INSERT INTO memory_threads(room,thread_key) VALUES ($1,$2)
         ON CONFLICT (room,thread_key) DO UPDATE SET thread_key=EXCLUDED.thread_key
         RETURNING id",
    )
    .bind(actor.room.as_str())
    .bind(thread.as_str())
    .fetch_one(&mut *tx)
    .await?;

    let added: Vec<i64> = sqlx::query_scalar(
        "INSERT INTO memory_thread_members(thread_id,memory_id) SELECT $1, unnest($2::bigint[])
         ON CONFLICT (thread_id,memory_id) DO NOTHING RETURNING memory_id",
    )
    .bind(thread_id)
    .bind(&ids)
    .fetch_all(&mut *tx)
    .await?;

    let mut joined = Vec::with_capacity(rows.len());
    for (memory_id, title) in rows {
        let linked_after = link_by_date(&mut tx, actor, thread_id, memory_id).await?;
        joined.push(Joined {
            memory_id,
            title,
            already_member: !added.contains(&memory_id),
            linked_after,
        });
    }
    tx.commit().await?;

    Ok(joined)
}

/// A member without a predecessor continues the latest earlier member the writer can read.
/// Existing links stay as written, even against date order, so its descendants are skipped.
// enough: a member dated between two linked members branches off the earlier one.
// Move the later link when a thread must stay one strict line.
async fn link_by_date(
    tx: &mut Transaction<'_, Postgres>,
    actor: &Actor,
    thread_id: i64,
    memory_id: i64,
) -> Result<Option<i64>, Error> {
    let previous = sqlx::query_scalar(
        "WITH joining AS (
             SELECT member.id, m.id AS memory_id,
                    coalesce(m.event_date, (m.created_at AT TIME ZONE 'UTC')::date) AS day
             FROM memory_thread_members member JOIN memories m ON m.id = member.memory_id
             WHERE member.thread_id = $1 AND member.memory_id = $2
               AND NOT EXISTS (SELECT FROM memory_thread_links link
                               WHERE link.thread_id = $1 AND link.next_member_id = member.id)
         ), previous AS (
             SELECT earlier.id, m.id AS memory_id, joining.id AS next_id
             FROM joining
             JOIN memory_thread_members earlier ON earlier.thread_id = $1
             JOIN memories m ON m.id = earlier.memory_id
             CROSS JOIN LATERAL (
                 SELECT coalesce(m.event_date, (m.created_at AT TIME ZONE 'UTC')::date) AS day
             ) dated
             WHERE (dated.day, m.id) < (joining.day, joining.memory_id)
               AND m.authority_state <> $4
               AND (m.operator_key IS NULL
                    OR akasha_visible($3, m.operator_key, m.scope, m.min_elevation))
               AND earlier.id NOT IN (SELECT memory_thread_descendants($1, joining.id))
             ORDER BY dated.day DESC, m.id DESC LIMIT 1
         ), linked AS (
             INSERT INTO memory_thread_links(thread_id,previous_member_id,next_member_id)
             SELECT $1, id, next_id FROM previous
         )
         SELECT memory_id FROM previous",
    )
    .bind(thread_id)
    .bind(memory_id)
    .bind(actor.operator.as_str())
    .bind(RecordAuthority::Archived.as_str())
    .fetch_optional(&mut **tx)
    .await?;

    Ok(previous)
}
