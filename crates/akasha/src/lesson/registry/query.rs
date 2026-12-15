use super::family::LessonFamily;
use super::keys::{KEY_FAMILY_SQL, KeyScope};
use super::project::{PROJECT_SLUG_SQL, project_slug};
use crate::config::{AppError, ROOM_KEY_RE};
use crate::lesson::defaults::default_twelve;
use crate::settings::RoomSettings;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, QueryBuilder, Row};
use std::collections::BTreeSet;

const LESSON_SELECT: &str = "SELECT id,lesson_key,kind_path,scope,project,voice,register,shape,stage,title,lesson,trigger_context,proof_pattern,example_text,example_cmd,writers,tools,negation_of,language_keys,technology_keys,tags,thread_keys,always_on,condition,ast_condition,trigger_scope,interrupt_mode,repeat_cooldown_secs FROM lessons";
// Audio lesson vectors are indexed with English stemming; the room language
// controls every other family, but this asymmetry must stay paired to that index.
const AUDIO_LESSON_LANGUAGE: &str = "english";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct LessonQueryParams {
    pub room: String,
    #[serde(rename = "type")]
    pub family: LessonFamily,
    #[serde(default)]
    pub shape: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub register: Option<String>,
    #[serde(default)]
    pub stage: Option<String>,
    #[serde(default)]
    pub language_keys: Vec<String>,
    #[serde(default)]
    pub technology_keys: Vec<String>,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub always_on: bool,
    #[serde(default)]
    pub trigger_only: bool,
    #[serde(default)]
    pub limit: Option<u32>,
    /// Direct lookup by lesson ID inside the family. A map names lessons by
    /// number, so the number must reach the row without eligibility keys.
    #[serde(default)]
    pub ids: Vec<i64>,
}
impl LessonQueryParams {
    pub fn effective_limit(&self) -> u32 {
        self.limit.unwrap_or(if self.ids.is_empty() {
            default_twelve()
        } else {
            self.ids.len() as u32
        })
    }

    pub fn validate(&self) -> Result<(), AppError> {
        if !ROOM_KEY_RE.is_match(&self.room) {
            return Err(AppError::Invalid("room must be a lowercase slug".into()));
        }
        if self.family == LessonFamily::Project
            && self.ids.is_empty()
            && self.project.as_deref().is_none_or(|v| v.trim().is_empty())
        {
            return Err(AppError::Invalid("project lessons require project".into()));
        }
        if self.limit == Some(0) {
            return Err(AppError::Invalid("limit must be positive".into()));
        }
        Ok(())
    }
    fn scopes(&self) -> Vec<String> {
        if self.room == "house" {
            vec!["house".into()]
        } else {
            vec!["house".into(), self.room.clone()]
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LessonRecord {
    pub id: i64,
    #[serde(rename = "type")]
    pub family: String,
    pub kind_path: String,
    pub scope: String,
    pub project: Option<String>,
    pub voice: Option<String>,
    pub register: Vec<String>,
    pub shape: Option<String>,
    pub stage: Vec<String>,
    pub title: String,
    pub lesson: String,
    pub trigger_context: Option<String>,
    pub proof_pattern: Option<String>,
    pub example_text: Option<String>,
    pub example_command: Option<String>,
    pub writers: Vec<String>,
    pub tools: Vec<String>,
    pub negation_of: Option<i64>,
    pub language_keys: Vec<String>,
    pub technology_keys: Vec<String>,
    pub thread_keys: Vec<String>,
    pub tags: Vec<String>,
    pub always_on: bool,
    pub condition: Vec<String>,
    pub ast_condition: Vec<String>,
    pub trigger_scope: Vec<String>,
    pub interrupt_mode: Option<String>,
    pub repeat_cooldown_secs: Option<i32>,
}
fn lesson_record(row: &sqlx::postgres::PgRow) -> Result<LessonRecord, sqlx::Error> {
    Ok(LessonRecord {
        id: row.try_get("id")?,
        family: row.try_get("lesson_key")?,
        kind_path: row.try_get("kind_path")?,
        scope: row.try_get("scope")?,
        project: row.try_get("project")?,
        voice: row.try_get("voice")?,
        register: row.try_get("register")?,
        shape: row.try_get("shape")?,
        stage: row.try_get("stage")?,
        title: row.try_get("title")?,
        lesson: row.try_get("lesson")?,
        trigger_context: row.try_get("trigger_context")?,
        proof_pattern: row.try_get("proof_pattern")?,
        example_text: row.try_get("example_text")?,
        example_command: row.try_get("example_cmd")?,
        writers: row.try_get("writers")?,
        tools: row.try_get("tools")?,
        negation_of: row.try_get("negation_of")?,
        language_keys: row.try_get("language_keys")?,
        technology_keys: row.try_get("technology_keys")?,
        thread_keys: row.try_get("thread_keys")?,
        tags: row.try_get("tags")?,
        always_on: row.try_get("always_on")?,
        condition: row.try_get("condition")?,
        ast_condition: row.try_get("ast_condition")?,
        trigger_scope: row.try_get("trigger_scope")?,
        interrupt_mode: row.try_get("interrupt_mode")?,
        repeat_cooldown_secs: row.try_get("repeat_cooldown_secs")?,
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LessonTaxonomy {
    pub kind_path: String,
    pub shape: Option<String>,
    pub count: i64,
    pub always_on_count: i64,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LessonFilters {
    pub room: String,
    pub scopes: Vec<String>,
    pub shape: Option<String>,
    pub project: Option<String>,
    pub register: Option<String>,
    pub stage: Option<String>,
    pub language_keys: Vec<String>,
    pub technology_keys: Vec<String>,
    pub tag: Option<String>,
    pub query: Option<String>,
    pub always_on: bool,
    pub trigger_only: bool,
    pub limit: u32,
    pub ids: Vec<i64>,
}
#[derive(Debug, Serialize)]
pub struct LessonQueryResult {
    pub ok: bool,
    #[serde(rename = "type")]
    pub family: String,
    pub filters: LessonFilters,
    pub lessons: Vec<LessonRecord>,
    pub taxonomy: Vec<LessonTaxonomy>,
}

/// Keys narrow, they never exclude by absence. A query without keys sees every
/// lesson; a query with keys sees unkeyed lessons plus lessons whose key
/// family meets the request, so `bend` reaches a row keyed `bend-2` while
/// `bend-1` does not (see `keys.rs`; `KeyScope::admits` is the Rust twin).
/// The old form hid every keyed lesson from a bare query (memories 3512, 4284).
fn eligibility(qb: &mut QueryBuilder<'_, Postgres>, language: &[String], technology: &[String]) {
    for (column, keys) in [("language_keys", language), ("technology_keys", technology)] {
        let scope = KeyScope::new(keys);
        if scope.is_empty() {
            continue;
        }
        qb.push(format!(
            " AND (cardinality({column}) = 0 OR EXISTS (SELECT 1 FROM unnest({column}) AS k WHERE lower(k) = ANY("
        ))
        .push_bind(scope.accepted.into_iter().collect::<Vec<_>>())
        .push(format!(") OR {KEY_FAMILY_SQL} = ANY("))
        .push_bind(scope.requested.into_iter().collect::<Vec<_>>())
        .push(")))");
    }
}

/// A registry query matches any term, not every term. `plainto_tsquery` ANDs
/// each word, so a natural multi-word query almost always returned zero rows;
/// joining the words with OR under `websearch_to_tsquery` lets `ts_rank` do
/// the sorting while every single-term match stays reachable.
fn any_term_query(query: &str) -> String {
    query.split_whitespace().collect::<Vec<_>>().join(" OR ")
}

pub async fn lesson_query(
    pool: &PgPool,
    params: LessonQueryParams,
) -> Result<LessonQueryResult, AppError> {
    params.validate()?;
    let settings = RoomSettings::load(pool, &params.room).await?;
    let limit = params.effective_limit();
    let scopes = params.scopes();
    let mut qb = QueryBuilder::<Postgres>::new(LESSON_SELECT);
    qb.push(" WHERE lesson_key = ")
        .push_bind(params.family.as_str());
    if params.family == LessonFamily::Coding {
        qb.push(" AND scope = ANY(")
            .push_bind(scopes.clone())
            .push(")");
    }
    if let Some(project) = params.project.as_ref() {
        qb.push(" AND project = ").push_bind(project);
    }
    if let Some(shape) = params.shape.as_ref() {
        qb.push(" AND shape = ").push_bind(shape);
    }
    if let Some(register) = params.register.as_ref() {
        qb.push(" AND ")
            .push_bind(register)
            .push(" = ANY(register)");
    }
    if let Some(stage) = params.stage.as_ref() {
        qb.push(" AND ").push_bind(stage).push(" = ANY(stage)");
    }
    if let Some(tag) = params.tag.as_ref().filter(|value| !value.trim().is_empty()) {
        qb.push(" AND ")
            .push_bind(tag.trim().to_owned())
            .push(" = ANY(tags)");
    }
    let direct = !params.ids.is_empty();
    if direct {
        qb.push(" AND id = ANY(")
            .push_bind(params.ids.clone())
            .push(")");
    } else {
        eligibility(&mut qb, &params.language_keys, &params.technology_keys);
    }
    if params.always_on {
        qb.push(" AND always_on");
    }
    if params.trigger_only {
        qb.push(" AND (condition <> '{}' OR ast_condition <> '{}')");
    }
    if let Some(query) = params.query.as_ref().filter(|v| !v.is_empty()) {
        qb.push(" AND lesson_tsv @@ websearch_to_tsquery(CASE WHEN lesson_key = 'audio' THEN ")
            .push_bind(AUDIO_LESSON_LANGUAGE)
            .push("::regconfig ELSE ")
            .push_bind(settings.house_language.clone())
            .push("::regconfig END, ")
            .push_bind(any_term_query(query))
            .push(")");
    }
    let rank = params
        .query
        .as_deref()
        .map(any_term_query)
        .unwrap_or_default();
    qb.push(" ORDER BY always_on DESC, CASE WHEN ")
        .push_bind(rank.clone())
        .push(
            " <> '' THEN ts_rank(lesson_tsv, websearch_to_tsquery(CASE WHEN lesson_key = 'audio' THEN ",
        )
        .push_bind(AUDIO_LESSON_LANGUAGE)
        .push("::regconfig ELSE ")
        .push_bind(settings.house_language)
        .push("::regconfig END, ")
        .push_bind(rank)
        .push(")) ELSE 0 END DESC, updated_at DESC, id LIMIT ")
        .push_bind(i64::from(limit));
    let mut lessons = qb
        .build()
        .fetch_all(pool)
        .await?
        .iter()
        .map(lesson_record)
        .collect::<Result<Vec<_>, _>>()?;

    let expansion_keys = lessons
        .iter()
        .flat_map(|row| row.thread_keys.iter())
        .filter(|key| !key.trim().is_empty())
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    if !direct && !expansion_keys.is_empty() && lessons.len() < limit as usize {
        let ids = lessons.iter().map(|row| row.id).collect::<Vec<_>>();
        let mut expand = QueryBuilder::<Postgres>::new(LESSON_SELECT);
        expand
            .push(" WHERE lesson_key = ")
            .push_bind(params.family.as_str())
            .push(" AND thread_keys && ")
            .push_bind(expansion_keys)
            .push(" AND NOT (id = ANY(")
            .push_bind(ids)
            .push("))");
        if params.family == LessonFamily::Coding {
            expand
                .push(" AND scope = ANY(")
                .push_bind(scopes.clone())
                .push(")");
        }
        if let Some(project) = params.project.as_ref() {
            expand.push(" AND project = ").push_bind(project);
        }
        if let Some(tag) = params.tag.as_ref().filter(|value| !value.trim().is_empty()) {
            expand
                .push(" AND ")
                .push_bind(tag.trim().to_owned())
                .push(" = ANY(tags)");
        }
        eligibility(&mut expand, &params.language_keys, &params.technology_keys);
        if params.always_on {
            expand.push(" AND always_on");
        }
        if params.trigger_only {
            expand.push(" AND (condition <> '{}' OR ast_condition <> '{}')");
        }
        expand
            .push(" ORDER BY always_on DESC, updated_at DESC, id LIMIT ")
            .push_bind((limit as usize - lessons.len()) as i64);
        let rows = expand.build().fetch_all(pool).await?;
        lessons.extend(
            rows.iter()
                .map(lesson_record)
                .collect::<Result<Vec<_>, _>>()?,
        );
    }

    let mut taxonomy_q = QueryBuilder::<Postgres>::new(
        "SELECT kind_path,shape,COUNT(*) AS count,COUNT(*) FILTER (WHERE always_on) AS always_on_count FROM lessons WHERE lesson_key = ",
    );
    taxonomy_q.push_bind(params.family.as_str());
    if params.family == LessonFamily::Coding {
        taxonomy_q
            .push(" AND scope = ANY(")
            .push_bind(scopes.clone())
            .push(")");
    }
    if let Some(project) = params.project.as_ref() {
        taxonomy_q.push(" AND project = ").push_bind(project);
    }
    if let Some(tag) = params.tag.as_ref().filter(|value| !value.trim().is_empty()) {
        taxonomy_q
            .push(" AND ")
            .push_bind(tag.trim().to_owned())
            .push(" = ANY(tags)");
    }
    if direct {
        taxonomy_q
            .push(" AND id = ANY(")
            .push_bind(params.ids.clone())
            .push(")");
    } else {
        eligibility(
            &mut taxonomy_q,
            &params.language_keys,
            &params.technology_keys,
        );
    }
    if params.always_on {
        taxonomy_q.push(" AND always_on");
    }
    if params.trigger_only {
        taxonomy_q.push(" AND (condition <> '{}' OR ast_condition <> '{}')");
    }
    taxonomy_q.push(" GROUP BY kind_path,shape ORDER BY count DESC,kind_path");
    let taxonomy = taxonomy_q
        .build()
        .fetch_all(pool)
        .await?
        .iter()
        .map(|row| {
            Ok(LessonTaxonomy {
                kind_path: row.try_get("kind_path")?,
                shape: row.try_get("shape")?,
                count: row.try_get("count")?,
                always_on_count: row.try_get("always_on_count")?,
            })
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()?;
    Ok(LessonQueryResult {
        ok: true,
        family: params.family.as_str().into(),
        filters: LessonFilters {
            room: params.room,
            scopes: if params.family == LessonFamily::Coding {
                scopes
            } else {
                vec![]
            },
            shape: params.shape,
            project: params.project,
            register: params.register,
            stage: params.stage,
            language_keys: params.language_keys,
            technology_keys: params.technology_keys,
            tag: params.tag,
            query: params.query,
            always_on: params.always_on,
            trigger_only: params.trigger_only,
            limit,
            ids: params.ids,
        },
        lessons,
        taxonomy,
    })
}

/// Every lesson the House hands a session unasked, as one snapshot in key
/// order: always-on lessons, `contextual` lessons, and approved native guards
/// that carry a pattern. Coding answers to the house and this room, project
/// lessons to the active project's slug; writing, design and audio keep the
/// reach `lesson_query` gives them. Project-bound coding stays in: its trigger
/// globs fence it at match time. Uncapped on purpose; a LIMIT drops silently.
pub async fn lesson_delivery_rows(
    pool: &PgPool,
    room: &str,
    active_project: Option<&str>,
) -> Result<Vec<LessonRecord>, AppError> {
    if !ROOM_KEY_RE.is_match(room) {
        return Err(AppError::Invalid("room must be a lowercase slug".into()));
    }

    let sql = format!(
        "{LESSON_SELECT}
         WHERE (always_on
             OR 'contextual' = ANY(tags)
             OR ('ttsr-approved' = ANY(tags) AND (condition <> '{{}}' OR ast_condition <> '{{}}')))
           AND (lesson_key IN ('writing', 'design', 'audio')
             OR (lesson_key = 'coding' AND scope IN ('house', $1))
             OR (lesson_key = 'project' AND {PROJECT_SLUG_SQL} = $2))
         ORDER BY lesson_key, id"
    );

    let lessons = sqlx::query(&sql)
        .bind(room)
        .bind(active_project.and_then(project_slug))
        .fetch_all(pool)
        .await?
        .iter()
        .map(lesson_record)
        .collect::<Result<Vec<_>, _>>()?;

    Ok(lessons)
}
