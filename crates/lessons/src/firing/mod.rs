//! Match the active project's and universal triggers, then commit one fire per lesson.

mod contact;

use crate::Error;
use crate::store::{Lesson, Metadata};
use crate::triggers::{Match, Outcome, Surface, TriggerSpec, Urgency};
use contact::Contact;
pub use contact::stages;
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

    let rules: Vec<Rule> = sqlx::query_as(
        "SELECT id, revision, project, trigger_spec AS metadata FROM lessons
         WHERE scope IN ('house', $1) AND (project IS NULL OR project = $2)
           AND authority_state='active' AND trigger_spec IS NOT NULL ORDER BY id",
    )
    .bind(room.as_str())
    .bind(project.map(Slug::as_str))
    .fetch_all(pool)
    .await?;

    let mut report = Report::default();
    let mut hits = Vec::new();
    let contacts: Vec<_> = surfaces.iter().copied().map(Contact::new).collect();
    for rule in &rules {
        if let Some(hit) = rule.first_hit(&contacts, &mut report)? {
            hits.push(hit);
        }
    }

    if !hits.is_empty() {
        report.fired = record(pool, room, session, &hits).await?;
    }

    Ok(report)
}

#[derive(sqlx::FromRow)]
struct Rule {
    id: i64,
    revision: i64,
    project: Option<String>,
    metadata: Json<Metadata>,
}

impl Rule {
    fn first_hit<'a>(
        &'a self,
        contacts: &[Contact<'a>],
        report: &mut Report,
    ) -> Result<Option<Hit<'a>>, Error> {
        let spec = self.metadata.trigger.as_ref();
        let matcher = spec
            .map(TriggerSpec::compile)
            .transpose()
            .map_err(|reason| sqlx::Error::Decode(reason.into()))?;
        let urgency = spec.map_or(Urgency::Remind, |s| s.urgency);
        // Explicit surface policies replace inference; blocks never inherit it.
        if let Some(matcher) = matcher {
            for (index, contact) in contacts.iter().enumerate() {
                let surface = contact.surface;
                match matcher.evaluate(surface) {
                    Outcome::NoMatch => continue,
                    Outcome::AstUnavailable => report.ast_unavailable.push((self.id, index)),
                    Outcome::Hit(matched) => {
                        return Ok(Some(Hit::new(
                            self.id,
                            self.revision,
                            index,
                            surface,
                            matched,
                            urgency,
                        )));
                    }
                }
            }
        }
        if urgency == Urgency::Block || spec.is_some_and(TriggerSpec::is_surface_only) {
            return Ok(None);
        }
        Ok(contacts.iter().enumerate().find_map(|(index, contact)| {
            let pattern = contact.activation(&self.metadata, self.project.as_deref())?;
            let matched = Match::Surface { pattern };
            Some(Hit::new(
                self.id,
                self.revision,
                index,
                contact.surface,
                matched,
                urgency,
            ))
        }))
    }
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
            Match::Surface { pattern } => ("surface", pattern, None),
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
            WHERE last_fire IS NULL OR (pattern_kind <> 'surface'
                AND extract(epoch FROM clock_timestamp() - last_fire)
                    >= (trigger_spec #>> '{trigger,repeat_cooldown_secs}')::bigint)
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
