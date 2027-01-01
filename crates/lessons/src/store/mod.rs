//! PostgreSQL registry. Scope is assigned by the authenticated caller, not by the wire payload.

mod search;
mod semantic;

pub use search::{Page, search, search_semantic};
pub use semantic::{TurnLesson, embed, embed_batch, turn_lessons};

use crate::{Error, triggers::TriggerSpec};
use hearth_ids::{CommonsOrRoomKey, LessonTag, NonEmptyText, PositiveId, Slug};
use protocol::commands::commons::{LessonFamily, LessonGuard, LessonUpdate};
use protocol::commands::memory::{LessonRequest, LessonWrite};
use serde::{Deserialize, Serialize};
use sqlx::{PgExecutor, PgPool, types::Json};

#[derive(Clone, Copy, Debug, Eq, PartialEq, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum Family {
    Coding,
    Project,
    Writing,
    Design,
    Audio,
}

impl From<LessonFamily> for Family {
    fn from(family: LessonFamily) -> Self {
        match family {
            LessonFamily::Coding => Self::Coding,
            LessonFamily::Project => Self::Project,
            LessonFamily::Writing => Self::Writing,
            LessonFamily::Design => Self::Design,
            LessonFamily::Audio => Self::Audio,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Metadata {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<LessonTag>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<Slug>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger: Option<TriggerSpec>,
}

#[derive(Debug, sqlx::FromRow)]
pub struct Lesson {
    pub rule: Option<String>,
    pub authority_state: String,
    pub superseded_by: Option<i64>,
    /// Requested legacy IDs, populated only by search.
    #[sqlx(default)]
    pub redirected_from: Vec<i64>,
    pub id: i64,
    pub family: Family,
    pub scope: String,
    pub project: Option<String>,
    pub slug: String,
    pub title: String,
    pub body: String,
    #[sqlx(json(nullable))]
    pub trigger_spec: Option<Metadata>,
}

/// Upsert one protocol lesson, usable inside a caller-owned promotion transaction.
/// An existing project's slug cannot be reassigned to another project.
/// Trigger policy changes only through `set_trigger`, even when the lesson is rewritten.
pub async fn write<'db>(
    db: impl PgExecutor<'db>,
    scope: &CommonsOrRoomKey,
    lesson: &LessonWrite,
) -> Result<Lesson, sqlx::Error> {
    persist(db, scope, lesson, None, false).await
}

/// The caller owns the transaction. A replacement inherits its predecessor's
/// scope unless `request.room` targets the House commons, and always gets a fresh ID.
pub async fn remember(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    actor_room: &CommonsOrRoomKey,
    target_scope: &CommonsOrRoomKey,
    request: &LessonRequest,
) -> Result<Lesson, sqlx::Error> {
    let rule = request.rule.as_ref().map(NonEmptyText::as_str);

    let Some(old) = request.supersedes else {
        return persist(&mut **tx, target_scope, &request.lesson, rule, false).await;
    };

    let (scope, slug): (String, String) = sqlx::query_as(
        "SELECT scope, slug FROM lessons WHERE id=$1 AND scope IN ('house',$2)
         AND authority_state='active' FOR UPDATE",
    )
    .bind(old.get())
    .bind(actor_room.as_str())
    .fetch_one(&mut **tx)
    .await?;

    let inherited = CommonsOrRoomKey::parse(scope).map_err(|e| sqlx::Error::Decode(e.into()))?;
    let write_scope = match request.room {
        Some(CommonsOrRoomKey::Commons) => CommonsOrRoomKey::Commons,
        _ => inherited,
    };

    // Move the active key aside until its successor exists for the authority
    // guard. Restore the historical slug in the same terminal transition.
    sqlx::query("UPDATE lessons SET slug='@replacing:' || id WHERE id=$1")
        .bind(old.get())
        .execute(&mut **tx)
        .await?;

    let successor = persist(&mut **tx, &write_scope, &request.lesson, rule, true).await?;

    sqlx::query(
        "UPDATE lessons SET slug=$2, authority_state='superseded', superseded_by=$3,
         updated_at=clock_timestamp() WHERE id=$1",
    )
    .bind(old.get())
    .bind(slug)
    .bind(successor.id)
    .execute(&mut **tx)
    .await?;

    Ok(successor)
}

struct LessonParts<'a> {
    family: Family,
    project: Option<&'a str>,
    slug: &'a Slug,
    title: &'a NonEmptyText<200>,
    body: &'a NonEmptyText<16_384>,
    metadata: WriteMetadata<'a>,
}

fn lesson_parts(lesson: &LessonWrite) -> LessonParts<'_> {
    let mut metadata = WriteMetadata::default();
    let (family, project, slug, title, body, tags) = match lesson {
        LessonWrite::Coding { slug, title, body, tags } => {
            (Family::Coding, None, slug, title, body, tags.as_slice())
        }
        LessonWrite::Project { project, slug, title, body, tags } => {
            (Family::Project, Some(project.as_str()), slug, title, body, tags.as_slice())
        }
        LessonWrite::Writing { slug, title, body, tags } => {
            (Family::Writing, None, slug, title, body, tags.as_slice())
        }
        LessonWrite::Design { slug, title, body, tags } => {
            (Family::Design, None, slug, title, body, tags.as_slice())
        }
        LessonWrite::Audio { slug, title, body, stage, tags } => {
            metadata.stage = Some(stage);
            (Family::Audio, None, slug, title, body, tags.as_slice())
        }
    };

    if !tags.is_empty() {
        metadata.tags = Some(tags);
    }

    LessonParts { family, project, slug, title, body, metadata }
}

async fn persist<'db>(
    db: impl PgExecutor<'db>,
    scope: &CommonsOrRoomKey,
    lesson: &LessonWrite,
    rule: Option<&str>,
    replacing: bool,
) -> Result<Lesson, sqlx::Error> {
    let parts = lesson_parts(lesson);
    let (family, project, slug, title, body, metadata) = (
        parts.family,
        parts.project,
        parts.slug,
        parts.title,
        parts.body,
        parts.metadata,
    );

    sqlx::query_as(
        "INSERT INTO lessons (family, scope, project, slug, title, body, trigger_spec, rule)
         VALUES ($1, $2, $3, $4, $5, $6, NULLIF($7::jsonb, '{}'::jsonb), $8)
         ON CONFLICT (family, scope, slug) WHERE authority_state='active' DO UPDATE
         SET title = EXCLUDED.title, body = EXCLUDED.body, rule = coalesce(EXCLUDED.rule, lessons.rule),
             trigger_spec = NULLIF(coalesce(lessons.trigger_spec, '{}'::jsonb) ||
                                   coalesce(EXCLUDED.trigger_spec, '{}'::jsonb), '{}'::jsonb),
             updated_at = clock_timestamp()
         WHERE NOT $9 AND lessons.project IS NOT DISTINCT FROM EXCLUDED.project
         RETURNING *",
    )
    .bind(family)
    .bind(scope.as_str())
    .bind(project)
    .bind(slug.as_str())
    .bind(title.as_str())
    .bind(body.as_str())
    .bind(Json(metadata))
    .bind(rule)
    .bind(replacing)
    .fetch_one(db)
    .await
}

/// Read an exact scoped identity. Absence does not disclose a row in another scope.
pub async fn get(
    pool: &PgPool,
    scope: &CommonsOrRoomKey,
    id: PositiveId,
) -> Result<Option<Lesson>, sqlx::Error> {
    sqlx::query_as("SELECT * FROM lessons WHERE scope = $1 AND id = $2")
        .bind(scope.as_str())
        .bind(id.get())
        .fetch_optional(pool)
        .await
}

/// Replace or clear the trigger without modifying family metadata.
pub async fn set_trigger<'db>(
    db: impl PgExecutor<'db>,
    scope: &CommonsOrRoomKey,
    id: PositiveId,
    trigger: Option<&TriggerSpec>,
) -> Result<Option<Lesson>, Error> {
    trigger
        .map(TriggerSpec::compile)
        .transpose()
        .map_err(Error::InvalidInput)?;

    let lesson = sqlx::query_as(
        "UPDATE lessons SET trigger_spec = NULLIF(
             (coalesce(trigger_spec, '{}'::jsonb) - 'trigger') ||
             CASE WHEN $3::jsonb IS NULL THEN '{}'::jsonb ELSE jsonb_build_object('trigger', $3::jsonb) END,
             '{}'::jsonb), updated_at = clock_timestamp()
         WHERE scope = $1 AND id = $2 AND authority_state='active' RETURNING *",
    )
    .bind(scope.as_str()).bind(id.get()).bind(trigger.map(Json))
    .fetch_optional(db).await?;
    Ok(lesson)
}

/// Edit a lesson in the caller's scope or the commons, guarded by family, ID and title.
pub async fn update<'db>(
    db: impl PgExecutor<'db>,
    scope: &CommonsOrRoomKey,
    request: &LessonUpdate,
) -> Result<Option<Lesson>, Error> {
    let LessonUpdate { target, patch } = request;

    if *patch == Default::default() {
        return Err(Error::InvalidInput("the patch changes nothing"));
    }

    let trigger = patch.trigger.clone().map(TriggerSpec::from);
    // Only the empty patch disarms. Validate scoped reminders and refuse
    // conditionless blocks instead of silently removing the previous policy.
    let armed = trigger
        .as_ref()
        .filter(|spec| **spec != TriggerSpec::default());

    armed
        .map(TriggerSpec::compile)
        .transpose()
        .map_err(Error::InvalidInput)?;

    let metadata = WriteMetadata {
        tags: patch.tags.as_deref(),
        trigger: armed,
        ..WriteMetadata::default()
    };

    let lesson = sqlx::query_as(
        "UPDATE lessons SET title = coalesce($5, title), body = coalesce($6, body),
             rule = coalesce($9, rule),
             authority_state = CASE WHEN $10 THEN 'archived' ELSE 'active' END,
             archived_at = CASE WHEN $10 THEN clock_timestamp() END,
             trigger_spec = NULLIF(
                 (CASE WHEN $7 THEN coalesce(trigger_spec, '{}'::jsonb) - 'trigger'
                       ELSE coalesce(trigger_spec, '{}'::jsonb) END) || $8::jsonb, '{}'::jsonb),
             updated_at = clock_timestamp()
         WHERE scope IN ('house', $1) AND family = $2 AND id = $3 AND title = $4
           AND authority_state='active' RETURNING *",
    )
    .bind(scope.as_str())
    .bind(Family::from(target.family))
    .bind(target.id.get())
    .bind(target.expected_title.as_str())
    .bind(patch.title.as_ref().map(NonEmptyText::as_str))
    .bind(patch.body.as_ref().map(NonEmptyText::as_str))
    .bind(trigger.is_some())
    .bind(Json(metadata))
    .bind(patch.rule.as_ref().map(NonEmptyText::as_str))
    .bind(patch.archive)
    .fetch_optional(db)
    .await?;
    Ok(lesson)
}

/// Permanently remove one lesson. Firing history prevents deletion.
/// Returns false when the scope, family, ID or title did not match.
pub async fn delete<'db>(
    db: impl PgExecutor<'db>,
    scope: &CommonsOrRoomKey,
    target: &LessonGuard,
) -> Result<bool, sqlx::Error> {
    let removed = sqlx::query(
        "DELETE FROM lessons WHERE scope = $1 AND family = $2 AND id = $3 AND title = $4
           AND authority_state='active'",
    )
    .bind(scope.as_str())
    .bind(Family::from(target.family))
    .bind(target.id.get())
    .bind(target.expected_title.as_str())
    .execute(db)
    .await?;
    Ok(removed.rows_affected() == 1)
}

#[derive(Default, Serialize)]
struct WriteMetadata<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    tags: Option<&'a [LessonTag]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stage: Option<&'a Slug>,
    #[serde(skip_serializing_if = "Option::is_none")]
    trigger: Option<&'a TriggerSpec>,
}
