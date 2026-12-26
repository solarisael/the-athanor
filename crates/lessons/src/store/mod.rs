//! PostgreSQL registry. Scope is assigned by the authenticated caller, not by the wire payload.

mod search;

pub use search::{Page, search};

use crate::{Error, triggers::TriggerSpec};
use hearth_ids::{CommonsOrRoomKey, LessonTag, NonEmptyText, PositiveId, Slug};
use protocol::commands::commons::{LessonFamily, LessonGuard, LessonUpdate};
use protocol::commands::memory::LessonWrite;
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
    let mut metadata = WriteMetadata::default();
    let (family, project, slug, title, body) = match lesson {
        LessonWrite::Coding {
            slug,
            title,
            body,
            tags,
        } => {
            metadata.tags = Some(tags);
            (Family::Coding, None, slug, title, body)
        }
        LessonWrite::Project {
            project,
            slug,
            title,
            body,
        } => (Family::Project, Some(project.as_str()), slug, title, body),
        LessonWrite::Writing { slug, title, body } => (Family::Writing, None, slug, title, body),
        LessonWrite::Design { slug, title, body } => (Family::Design, None, slug, title, body),
        LessonWrite::Audio {
            slug,
            title,
            body,
            stage,
        } => {
            metadata.stage = Some(stage);
            (Family::Audio, None, slug, title, body)
        }
    };

    sqlx::query_as(
        "INSERT INTO lessons (family, scope, project, slug, title, body, trigger_spec)
         VALUES ($1, $2, $3, $4, $5, $6, NULLIF($7::jsonb, '{}'::jsonb))
         ON CONFLICT (family, scope, slug) DO UPDATE
         SET title = EXCLUDED.title, body = EXCLUDED.body,
             trigger_spec = NULLIF(coalesce(lessons.trigger_spec, '{}'::jsonb) ||
                                   coalesce(EXCLUDED.trigger_spec, '{}'::jsonb), '{}'::jsonb),
             updated_at = clock_timestamp()
         WHERE lessons.project IS NOT DISTINCT FROM EXCLUDED.project
         RETURNING *",
    )
    .bind(family)
    .bind(scope.as_str())
    .bind(project)
    .bind(slug.as_str())
    .bind(title.as_str())
    .bind(body.as_str())
    .bind(Json(metadata))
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
    if let Some(spec) = trigger {
        spec.compile().map_err(Error::InvalidInput)?;
    }

    let lesson = sqlx::query_as(
        "UPDATE lessons SET trigger_spec = NULLIF(
             (coalesce(trigger_spec, '{}'::jsonb) - 'trigger') ||
             CASE WHEN $3::jsonb IS NULL THEN '{}'::jsonb ELSE jsonb_build_object('trigger', $3::jsonb) END,
             '{}'::jsonb), updated_at = clock_timestamp()
         WHERE scope = $1 AND id = $2 RETURNING *",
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
    let armed = trigger.as_ref().filter(|spec| !spec.is_empty());

    if let Some(spec) = armed {
        spec.compile().map_err(Error::InvalidInput)?;
    }

    let metadata = WriteMetadata {
        tags: patch.tags.as_deref(),
        trigger: armed,
        ..WriteMetadata::default()
    };

    let lesson = sqlx::query_as(
        "UPDATE lessons SET title = coalesce($5, title), body = coalesce($6, body),
             trigger_spec = NULLIF(
                 (CASE WHEN $7 THEN coalesce(trigger_spec, '{}'::jsonb) - 'trigger'
                       ELSE coalesce(trigger_spec, '{}'::jsonb) END) || $8::jsonb, '{}'::jsonb),
             updated_at = clock_timestamp()
         WHERE scope IN ('house', $1) AND family = $2 AND id = $3 AND title = $4 RETURNING *",
    )
    .bind(scope.as_str())
    .bind(Family::from(target.family))
    .bind(target.id.get())
    .bind(target.expected_title.as_str())
    .bind(patch.title.as_ref().map(NonEmptyText::as_str))
    .bind(patch.body.as_ref().map(NonEmptyText::as_str))
    .bind(trigger.is_some())
    .bind(Json(metadata))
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
        "DELETE FROM lessons WHERE scope = $1 AND family = $2 AND id = $3 AND title = $4",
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
