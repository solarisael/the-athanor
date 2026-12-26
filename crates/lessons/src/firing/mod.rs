//! Match the active project's and universal triggers, then commit one fire per lesson.

use crate::Error;
use crate::store::Lesson;
use crate::triggers::{Match, Outcome, Surface, TriggerSpec, Urgency};
use hearth_ids::{RoomKey, Slug};
use serde::Serialize;
use sqlx::{PgPool, types::Json};

#[derive(Debug, Default)]
pub struct Report {
    pub fired: Vec<Fire>,
    /// (Lesson ID, surface index) pairs where no AST grammar was available.
    pub ast_unavailable: Vec<(i64, usize)>,
}

#[derive(Debug, sqlx::FromRow)]
pub struct Fire {
    #[sqlx(flatten)]
    pub lesson: Lesson,
    pub surface_index: i32,
    pub pattern_kind: String,
    pub matched_pattern: String,
    pub match_start: Option<i64>,
    pub fires: i64,
}

#[derive(Serialize)]
struct Hit<'a> {
    lesson_id: i64,
    revision: i64,
    surface_index: usize,
    surface: &'static str,
    tool_name: Option<&'a str>,
    path: Option<&'a str>,
    pattern_kind: &'static str,
    matched_pattern: &'a str,
    match_start: Option<usize>,
    urgency: Urgency,
}

/// The session belongs to the authenticated harness. A missing project never
/// admits project-specific rules. No payload text is written to the ledger.
pub async fn match_and_record(
    pool: &PgPool,
    room: &RoomKey,
    session: &str,
    project: Option<&Slug>,
    surfaces: &[Surface<'_>],
) -> Result<Report, Error> {
    if session.trim().is_empty() || !(1..=16).contains(&surfaces.len()) {
        return Err(Error::InvalidInput("expected a session and 1–16 surfaces"));
    }

    let rules: Vec<(i64, i64, Json<TriggerSpec>)> = sqlx::query_as(
        "SELECT id, revision, trigger_spec->'trigger' FROM lessons
         WHERE scope IN ('house', $1) AND (project IS NULL OR project = $2)
           AND authority_state='active' AND trigger_spec ? 'trigger' ORDER BY id",
    )
    .bind(room.as_str())
    .bind(project.map(Slug::as_str))
    .fetch_all(pool)
    .await?;

    let mut report = Report::default();
    let mut hits = Vec::new();
    for (id, revision, spec) in &rules {
        // The caller did not send this trigger, so a bad one is a storage fault.
        let matcher = spec
            .compile()
            .map_err(|reason| sqlx::Error::Decode(reason.into()))?;

        for (index, &surface) in surfaces.iter().enumerate() {
            match matcher.evaluate(surface) {
                Outcome::NoMatch => continue,
                Outcome::AstUnavailable => report.ast_unavailable.push((*id, index)),
                Outcome::Hit(matched) => {
                    hits.push(Hit::new(
                        *id,
                        *revision,
                        index,
                        surface,
                        matched,
                        spec.urgency,
                    ));
                    break;
                }
            }
        }
    }

    if !hits.is_empty() {
        report.fired = record(pool, room, session, &hits).await?;
    }

    Ok(report)
}

impl<'a> Hit<'a> {
    fn new(
        lesson_id: i64,
        revision: i64,
        surface_index: usize,
        surface: Surface<'a>,
        matched: Match<'a>,
        urgency: Urgency,
    ) -> Self {
        let (surface, tool_name, path) = match surface {
            Surface::Prose(_) => ("prose", None, None),
            Surface::Tool { name, path, .. } => ("tool", Some(name), path),
        };
        let (pattern_kind, matched_pattern, match_start) = match matched {
            Match::Regex { pattern, start } => ("regex", pattern, Some(start)),
            Match::Ast { pattern } => ("ast", pattern, None),
        };

        Self {
            lesson_id,
            revision,
            surface_index,
            surface,
            tool_name,
            path,
            pattern_kind,
            matched_pattern,
            match_start,
            urgency,
        }
    }
}

async fn record(
    pool: &PgPool,
    room: &RoomKey,
    session: &str,
    hits: &[Hit<'_>],
) -> Result<Vec<Fire>, Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;

    // Shared locks fence edits without excluding other rooms. Serialize room
    // counts in lesson order, then read history in a fresh statement snapshot.
    let locked = sqlx::query(
        "SELECT pg_advisory_xact_lock(hashtextextended('lesson-fire:' || $2::text, l.id))
         FROM lessons l JOIN jsonb_to_recordset($1) AS h(lesson_id bigint, revision bigint)
           ON l.id = h.lesson_id AND l.revision = h.revision
         WHERE l.authority_state='active'
         ORDER BY l.id FOR SHARE OF l",
    )
    .bind(Json(hits))
    .bind(room.as_str())
    .execute(&mut *tx)
    .await?;

    if locked.rows_affected() != hits.len() as u64 {
        return Err(Error::Changed);
    }

    let fires = sqlx::query_as(
        "WITH hits AS (
            SELECT * FROM jsonb_to_recordset($1) AS h(
                lesson_id bigint, surface_index int, surface text, tool_name text, path text,
                pattern_kind text, matched_pattern text, match_start bigint, urgency text)
         ), history AS (
            SELECT lesson_id, count(*) AS fires, max(fired_at) FILTER (WHERE session_id = $3) AS last_fire
            FROM lesson_trigger_events JOIN hits USING (lesson_id) WHERE room = $2 GROUP BY lesson_id
         ), recorded AS (
            INSERT INTO lesson_trigger_events
                (lesson_id,room,session_id,surface,tool_name,path,pattern_kind,matched_pattern,urgency)
            SELECT lesson_id,$2,$3,surface,tool_name,path,pattern_kind,matched_pattern,urgency
            FROM hits LEFT JOIN history USING (lesson_id) JOIN lessons ON id = lesson_id
            WHERE last_fire IS NULL OR extract(epoch FROM clock_timestamp() - last_fire)
                    >= (trigger_spec #>> '{trigger,repeat_cooldown_secs}')::bigint
            RETURNING lesson_id
         )
         SELECT l.*, surface_index, pattern_kind, matched_pattern, match_start, coalesce(fires,0)+1 AS fires
         FROM recorded JOIN hits USING (lesson_id) LEFT JOIN history USING (lesson_id)
         JOIN lessons l ON l.id = lesson_id ORDER BY surface_index, l.id",
    )
    .bind(Json(hits))
    .bind(room.as_str())
    .bind(session)
    .fetch_all(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(fires)
}
