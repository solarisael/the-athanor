//! Match a harness action against the armed lessons.
//! A cooldown quiets reminders and ledger rows. It never lets a block through.

use crate::{F, registry::failure};
use dispatch_context::{Context, sql, storage};
use hearth_ids::{NonEmptyText, PositiveId, Slug};
use lessons::{
    firing::{self, Fire},
    store::{Family, Lesson},
    triggers::{Match, Outcome, Surface, TriggerSpec},
};
use protocol::commands::commons::{LessonFamily, LessonFire, LessonSurface, PatternKind, Reply};

pub async fn evaluate(
    ctx: &Context<'_>,
    session: &str,
    turn: Option<u32>,
    project: Option<Slug>,
    inputs: &[LessonSurface],
    choices: Vec<Slug>,
) -> F<Reply> {
    let active_project = project.as_ref().map(|p| p.as_str().to_owned());

    if is_quiet(ctx).await? {
        firing::advance_turn(ctx.pool, &ctx.actor.room, session, turn)
            .await
            .map_err(failure)?;

        return Ok(Reply::LessonsEvaluate {
            active_project,
            project_choices: Vec::new(),
            stages: Vec::new(),
            fired: Vec::new(),
            ast_unavailable: 0,
        });
    }

    let surfaces: Vec<_> = inputs.iter().map(surface).collect();

    let report = firing::match_and_record(
        ctx.pool,
        &ctx.actor.room,
        session,
        turn,
        project.as_ref(),
        &surfaces,
    )
    .await
    .map_err(failure)?;

    let mut fired = report
        .fired
        .into_iter()
        .map(recorded)
        .collect::<F<Vec<_>>>()?;
    let repeated = repeated_blocks(ctx, session, project.as_ref(), &surfaces, &fired).await?;
    fired.extend(repeated);

    let editing = surfaces.iter().any(is_edit);

    Ok(Reply::LessonsEvaluate {
        project_choices: if editing && active_project.is_none() {
            choices
        } else {
            Vec::new()
        },
        active_project,
        stages: firing::stages(&surfaces),
        fired,
        ast_unavailable: u32::try_from(report.ast_unavailable.len()).map_err(storage)?,
    })
}

fn is_edit(surface: &Surface<'_>) -> bool {
    matches!(
        surface,
        Surface::Tool {
            name: "edit" | "write" | "ast_edit",
            ..
        }
    )
}

async fn is_quiet(ctx: &Context<'_>) -> F<bool> {
    let mode: Option<String> = sqlx::query_scalar(
        "SELECT value_json->>'mode' FROM room_settings WHERE room=$1 AND key='recall-mode'",
    )
    .bind(ctx.actor.room.as_str())
    .fetch_optional(ctx.pool)
    .await
    .map_err(sql)?;

    Ok(mode.as_deref() == Some("quiet"))
}

#[derive(sqlx::FromRow)]
struct Rule {
    #[sqlx(flatten)]
    lesson: Lesson,
    fires: i64,
}

/// `match_and_record` leaves out every match its cooldown suppressed. Only a lesson
/// that already fired in this session can be missing, so only those are matched again.
async fn repeated_blocks(
    ctx: &Context<'_>,
    session: &str,
    project: Option<&Slug>,
    surfaces: &[Surface<'_>],
    fired: &[LessonFire],
) -> F<Vec<LessonFire>> {
    let reported: Vec<_> = fired.iter().map(|fire| fire.lesson_id.get()).collect();
    // Stored triggers may omit urgency, which defaults to block.
    let rules: Vec<Rule> = sqlx::query_as(
        "SELECT l.*, (SELECT count(*) FROM lesson_trigger_events e
                      WHERE e.lesson_id = l.id AND e.room = $1) AS fires
         FROM lessons l
         WHERE l.scope IN ('house', $1) AND (l.project IS NULL OR l.project = $2)
           AND l.authority_state='active' AND l.trigger_spec ? 'trigger'
           AND l.trigger_spec #>> '{trigger,urgency}' IS DISTINCT FROM 'remind'
           AND l.id <> ALL($4)
           AND EXISTS (SELECT 1 FROM lesson_trigger_events e
                       WHERE e.lesson_id = l.id AND e.room = $1 AND e.session_id = $3)
         ORDER BY l.id",
    )
    .bind(ctx.actor.room.as_str())
    .bind(project.map(Slug::as_str))
    .bind(session)
    .bind(reported)
    .fetch_all(ctx.pool)
    .await
    .map_err(sql)?;

    let mut repeated = Vec::new();
    for Rule { lesson, fires } in rules {
        if let Some((kind, pattern)) = first_match(&lesson, surfaces)? {
            repeated.push(view(lesson, kind, pattern, fires)?);
        }
    }
    Ok(repeated)
}

fn first_match(lesson: &Lesson, surfaces: &[Surface<'_>]) -> F<Option<(PatternKind, String)>> {
    let matcher = trigger(lesson)?.compile().map_err(storage)?;
    Ok(surfaces
        .iter()
        .find_map(|&surface| match matcher.evaluate(surface) {
            Outcome::Hit(Match::Regex { pattern, .. }) => {
                Some((PatternKind::Regex, pattern.to_owned()))
            }
            Outcome::Hit(Match::Ast { pattern }) => Some((PatternKind::Ast, pattern.to_owned())),
            Outcome::NoMatch | Outcome::AstUnavailable | Outcome::Hit(Match::Surface { .. }) => {
                None
            }
        }))
}

fn recorded(fire: Fire) -> F<LessonFire> {
    let kind = match fire.pattern_kind.as_str() {
        "regex" => PatternKind::Regex,
        "ast" => PatternKind::Ast,
        "surface" => PatternKind::Surface,
        other => return Err(storage(other)),
    };
    view(fire.lesson, kind, fire.matched_pattern, fire.fires)
}

fn view(
    lesson: Lesson,
    pattern_kind: PatternKind,
    matched_pattern: String,
    fires: i64,
) -> F<LessonFire> {
    let urgency = match pattern_kind {
        PatternKind::Surface => lessons::triggers::Urgency::Remind,
        _ => trigger(&lesson)?.urgency,
    };
    Ok(LessonFire {
        lesson_id: PositiveId::parse(lesson.id).map_err(storage)?,
        family: match lesson.family {
            Family::Coding => LessonFamily::Coding,
            Family::Project => LessonFamily::Project,
            Family::Writing => LessonFamily::Writing,
            Family::Design => LessonFamily::Design,
            Family::Audio => LessonFamily::Audio,
        },
        body: match urgency {
            lessons::triggers::Urgency::Remind => {
                lesson.rule.unwrap_or_else(|| lesson.title.clone())
            }
            lessons::triggers::Urgency::Block => lesson.body,
        },
        title: lesson.title,
        urgency,
        pattern_kind,
        matched_pattern,
        fires,
    })
}

/// Only armed lessons are read here, so a missing trigger is a storage fault.
fn trigger(lesson: &Lesson) -> F<&TriggerSpec> {
    lesson
        .trigger_spec
        .as_ref()
        .and_then(|metadata| metadata.trigger.as_ref())
        .ok_or_else(|| storage("lesson trigger"))
}

fn surface(wire: &LessonSurface) -> Surface<'_> {
    match wire {
        LessonSurface::Prose { text } => Surface::Prose(text.as_str()),
        LessonSurface::Tool { name, path, text } => Surface::Tool {
            name: name.as_str(),
            path: path.as_ref().map(NonEmptyText::as_str),
            text: text.as_ref().map_or("", NonEmptyText::as_str),
        },
    }
}
