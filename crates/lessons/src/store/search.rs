//! Read one family across the room and the commons.

use super::{Family, Lesson};
use hearth_ids::{NonEmptyText, PositiveId, RoomKey, Slug};
use protocol::commands::commons::LessonsQuery;
use sqlx::PgPool;

pub struct Page {
    pub lessons: Vec<Lesson>,
    pub more: bool,
}

/// Project lessons need a project or exact IDs, so one project never reads as another's rules.
pub async fn search(
    pool: &PgPool,
    room: &RoomKey,
    request: &LessonsQuery,
) -> Result<Page, sqlx::Error> {
    let family = Family::from(request.family);
    let ids: Vec<_> = request.ids.iter().map(|id| PositiveId::get(*id)).collect();

    if family == Family::Project && request.project.is_none() && ids.is_empty() {
        return Err(sqlx::Error::Protocol(
            "project lessons require a project or exact ids".into(),
        ));
    }

    let default = if ids.is_empty() { 12 } else { 50 };
    let limit = request
        .limit
        .map_or(default, |n| usize::from(n.get().min(50)));

    let mut lessons: Vec<Lesson> = sqlx::query_as(
        "SELECT l.* FROM lessons l,
              to_tsvector('english', l.title || ' ' || l.body) AS words,
              websearch_to_tsquery('english', $7) AS wanted
         WHERE l.scope IN ('house', $1) AND l.family = $2
           AND ($3 = '{}'::bigint[] OR l.id = ANY($3))
           AND ($4::text IS NULL OR l.project = $4)
           AND ($5::text IS NULL OR l.trigger_spec->'tags' ? $5)
           AND ($6::text IS NULL OR l.trigger_spec->>'stage' = $6)
           AND ($7::text IS NULL OR words @@ wanted)
           AND (NOT $8 OR l.trigger_spec ? 'trigger')
         ORDER BY coalesce(ts_rank(words, wanted), 0) DESC, l.id
         LIMIT $9 OFFSET $10",
    )
    .bind(room.as_str())
    .bind(family)
    .bind(ids)
    .bind(request.project.as_ref().map(Slug::as_str))
    .bind(request.tag.as_ref().map(Slug::as_str))
    .bind(request.stage.as_ref().map(Slug::as_str))
    .bind(request.query.as_ref().map(NonEmptyText::as_str))
    .bind(request.trigger_only)
    .bind(limit as i64 + 1)
    .bind(i64::from(request.offset))
    .fetch_all(pool)
    .await?;

    let more = lessons.len() > limit;
    lessons.truncate(limit);
    Ok(Page { lessons, more })
}
