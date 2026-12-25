//! PostgreSQL registry. Scope is assigned by the authenticated caller, not by the wire payload.

use crate::triggers::TriggerSpec;
use hearth_ids::{CommonsOrRoomKey, PositiveId, Slug};
use protocol::commands::memory::LessonWrite;
use serde::{Deserialize, Serialize};
use sqlx::{PgExecutor, PgPool, types::Json};
use std::num::NonZeroU16;

#[derive(Clone, Copy, Debug, Eq, PartialEq, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum Family {
    Coding,
    Project,
    Writing,
    Design,
    Audio,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Metadata {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<Slug>,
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

/// Page one family in stable ID order. Project lessons require the active project.
pub async fn list(
    pool: &PgPool,
    scope: &CommonsOrRoomKey,
    family: Family,
    project: Option<&Slug>,
    after: Option<PositiveId>,
    limit: NonZeroU16,
) -> Result<Vec<Lesson>, sqlx::Error> {
    if family == Family::Project && project.is_none() {
        return Err(sqlx::Error::Protocol(
            "project lessons require a project".into(),
        ));
    }

    sqlx::query_as(
        "SELECT * FROM lessons WHERE scope = $1 AND family = $2
         AND ($3::text IS NULL OR project = $3) AND id > $4 ORDER BY id LIMIT $5",
    )
    .bind(scope.as_str())
    .bind(family)
    .bind(project.map(Slug::as_str))
    .bind(after.map_or(0, PositiveId::get))
    .bind(i64::from(limit.get().min(50)))
    .fetch_all(pool)
    .await
}

/// Replace or clear the trigger without modifying family metadata.
pub async fn set_trigger<'db>(
    db: impl PgExecutor<'db>,
    scope: &CommonsOrRoomKey,
    id: PositiveId,
    trigger: Option<&TriggerSpec>,
) -> Result<Option<Lesson>, sqlx::Error> {
    if let Some(spec) = trigger {
        spec.compile().map_err(sqlx::Error::Protocol)?;
    }

    sqlx::query_as(
        "UPDATE lessons SET trigger_spec = NULLIF(
             (coalesce(trigger_spec, '{}'::jsonb) - 'trigger') ||
             CASE WHEN $3::jsonb IS NULL THEN '{}'::jsonb ELSE jsonb_build_object('trigger', $3::jsonb) END,
             '{}'::jsonb), updated_at = clock_timestamp()
         WHERE scope = $1 AND id = $2 RETURNING *",
    )
    .bind(scope.as_str()).bind(id.get()).bind(trigger.map(Json))
    .fetch_optional(db).await
}

/// Permanently remove an exact scoped lesson. Firing history prevents deletion.
pub async fn delete<'db>(
    db: impl PgExecutor<'db>,
    scope: &CommonsOrRoomKey,
    id: PositiveId,
) -> Result<Option<Lesson>, sqlx::Error> {
    sqlx::query_as("DELETE FROM lessons WHERE scope = $1 AND id = $2 RETURNING *")
        .bind(scope.as_str())
        .bind(id.get())
        .fetch_optional(db)
        .await
}

#[derive(Default, Serialize)]
struct WriteMetadata<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    tags: Option<&'a [Slug]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stage: Option<&'a Slug>,
}
