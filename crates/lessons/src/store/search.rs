//! Read one family across the room and the commons.

use super::{Family, Lesson, semantic};
use crate::Error;
use akasha::recall::{Hits, QueryVector};
use hearth_ids::{LessonTag, NonEmptyText, PositiveId, RoomKey, Slug};
use protocol::commands::commons::LessonsQuery;
use sqlx::PgPool;

pub struct Page {
    pub lessons: Vec<Lesson>,
    pub more: bool,
}

pub async fn search(pool: &PgPool, room: &RoomKey, request: &LessonsQuery) -> Result<Page, Error> {
    page(pool, room, request, Hits::default()).await
}

pub async fn search_semantic(
    pool: &PgPool,
    room: &RoomKey,
    request: &LessonsQuery,
    vector: &QueryVector<'_>,
) -> Result<Page, Error> {
    let mut tx = semantic::snapshot(pool).await?;
    let hits = semantic::scores(
        &mut tx,
        room,
        request.project.as_ref(),
        Some(request.family.into()),
        vector,
        0.25,
    )
    .await?;
    let page = page(&mut *tx, room, request, hits).await?;
    tx.commit().await?;
    Ok(page)
}

/// Project lessons need a project or exact IDs, so one project never reads as another's rules.
async fn page<'db>(
    db: impl sqlx::PgExecutor<'db>,
    room: &RoomKey,
    request: &LessonsQuery,
    hits: Hits,
) -> Result<Page, Error> {
    let family = Family::from(request.family);
    let ids: Vec<_> = request.ids.iter().map(|id| PositiveId::get(*id)).collect();

    if let (Family::Project, None, []) = (family, &request.project, ids.as_slice()) {
        return Err(Error::InvalidInput(
            "project lessons require a project or exact ids",
        ));
    }

    // The ID filter already caps a short list. Expand the default page only for longer lists.
    let limit = request
        .limit
        .map_or(ids.len().max(12), |n| usize::from(n.get()));

    let mut lessons: Vec<Lesson> = sqlx::query_as(
        "SELECT l.* FROM lessons l
              LEFT JOIN unnest($11::bigint[], $12::float8[]) AS hit(id, score) USING(id),
              to_tsvector('english', concat_ws(' ', l.title, l.rule, l.body)) AS words,
              websearch_to_tsquery('english', $7) AS wanted
         WHERE l.scope IN ('house', $1) AND l.family = $2
           AND ($3 = '{}'::bigint[] OR l.id = ANY($3))
           AND ($4::text IS NULL OR l.project = $4)
           AND ($5::text IS NULL OR l.trigger_spec->'tags' ? $5)
           AND ($6::text IS NULL OR l.trigger_spec->>'stage' = $6)
           AND ($7::text IS NULL OR words @@ wanted OR hit.id IS NOT NULL)
           AND (NOT $8 OR l.trigger_spec ? 'trigger')
           AND (l.authority_state='active' OR $13 OR cardinality($3)>0)
         ORDER BY coalesce(ts_rank(words, wanted), 0) + coalesce(hit.score, 0) DESC, l.id
         LIMIT $9 OFFSET $10",
    )
    .bind(room.as_str())
    .bind(family)
    .bind(ids)
    .bind(request.project.as_ref().map(Slug::as_str))
    .bind(request.tag.as_ref().map(LessonTag::as_str))
    .bind(request.stage.as_ref().map(Slug::as_str))
    .bind(request.query.as_ref().map(NonEmptyText::as_str))
    .bind(request.trigger_only)
    .bind(limit as i64 + 1)
    .bind(i64::from(request.offset))
    .bind(hits.ids)
    .bind(hits.scores)
    .bind(request.include_inactive)
    .fetch_all(db)
    .await?;

    let more = lessons.len() > limit;
    lessons.truncate(limit);
    Ok(Page { lessons, more })
}
