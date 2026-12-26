//! Select the evidence source before doing any personal retrieval.
use crate::F;
use dispatch_context::{require_active_spirit, sql, storage};
use hearth_ids::{HarnessSession, RoomKey, Slug};
use jev_client::TurnJudge;
use orihon::Entry;
use presence::{LessonCard, Mode, PastTurn, PresenceFrame, RecallProfile, recall::Intent};
use protocol::{RecallHit, commands::PrepareContext};
use std::{future::Future, num::NonZeroU16};

/// What a starting session picks up, and the request for all other context inside the same budget.
pub struct Opening {
    pub rest: PrepareContext,
    section: String,
}

impl Opening {
    fn new(request: &PrepareContext, turns: Vec<Entry>) -> Self {
        let max_bytes = usize::from(request.max_bytes.get());
        let mut section = orihon_pickup::section(turns, (max_bytes / 2).saturating_sub(2));
        if !section.is_empty() {
            section.insert_str(0, "\n\n");
        }
        let left = u16::try_from(max_bytes - section.len()).ok();

        Self {
            rest: PrepareContext {
                max_bytes: left.and_then(NonZeroU16::new).unwrap_or(request.max_bytes),
                ..request.clone()
            },
            section,
        }
    }

    pub fn finish(self, context: String) -> String {
        context + &self.section
    }
}

/// A worker has no conversation to continue, and a quiet room asked for no automatic context.
fn caller<'a>(request: &'a PrepareContext, profile: &RecallProfile) -> Option<&'a HarnessSession> {
    let personal = request.familiar.is_none() && profile.requested != Some(Mode::Quiet);

    request.opening.as_ref().filter(|_| personal)
}

pub async fn opening(
    pool: &sqlx::PgPool,
    actor: &akasha::Actor,
    request: &PrepareContext,
    profile: &RecallProfile,
) -> F<Opening> {
    let Some(session) = caller(request, profile) else {
        return Ok(Opening::new(request, Vec::new()));
    };
    require_active_spirit(pool, actor, false).await?;
    let turns = orihon_pickup::postgres(pool, &actor.room, &actor.operator, Some(session))
        .await
        .map_err(storage)?;

    Ok(Opening::new(request, turns))
}

pub async fn vault_opening(
    archive: &orihon::FileArchive,
    modes: &recording::ModeLog,
    request: &PrepareContext,
    profile: &RecallProfile,
) -> F<Opening> {
    let Some(session) = caller(request, profile) else {
        return Ok(Opening::new(request, Vec::new()));
    };
    let mode = modes.lock().await.map_err(storage)?.mode();
    let turns = orihon_pickup::vault(archive, mode, session)
        .await
        .map_err(storage)?;

    Ok(Opening::new(request, turns))
}

pub async fn context<'a, 'j, FL, FR, FP>(
    room: &RoomKey,
    request: &'a PrepareContext,
    mut profile: RecallProfile,
    mut jev: Option<TurnJudge<'j>>,
    familiar: impl FnOnce(&'a str) -> FL,
    recall: impl FnOnce(NonZeroU16, Mode, Option<TurnJudge<'j>>) -> FR,
    past: impl FnOnce(()) -> FP,
) -> F<String>
where
    FL: Future<Output = F<String>>,
    FR: Future<Output = F<(Vec<RecallHit>, Vec<LessonCard>)>>,
    FP: Future<Output = F<Vec<PastTurn>>>,
{
    if let Some(name) = &request.familiar {
        if profile.requested == Some(Mode::Quiet) {
            return Ok(String::new());
        }
        return familiar(name.as_str()).await;
    }

    let query = request.query.as_str();
    if profile.requested.is_none() && task_request(query) {
        profile.intent = Intent::TechnicalProject;
    }
    jev_client::apply_mode(&mut jev, &mut profile, query).await;
    let plan = profile.plan(query);
    let bound = u16::try_from(plan.limit()).map_err(storage)?;
    let ((hits, cards), turns) = match NonZeroU16::new(bound) {
        Some(limit) => (recall(limit, plan.mode, jev).await?, past(()).await?),
        None => Default::default(),
    };
    Ok(presence::prepare_plan(
        room,
        &plan,
        &hits,
        &turns,
        &cards,
        usize::from(request.max_bytes.get()),
    ))
}

// A staged project scopes retrieval but is not by itself evidence of work.
// In Auto, look for a task verb rather than an incidental mention in conversation.
fn task_request(query: &str) -> bool {
    const VERBS: &[&str] = &[
        "build",
        "code",
        "debug",
        "design",
        "draft",
        "edit",
        "fix",
        "implement",
        "investigate",
        "optimize",
        "refactor",
        "review",
        "rewrite",
        "test",
        "write",
    ];
    query
        .split_whitespace()
        .find(|word| {
            !["can", "could", "you", "please"]
                .iter()
                .any(|s| word.eq_ignore_ascii_case(s))
        })
        .is_some_and(|word| VERBS.iter().any(|verb| word.eq_ignore_ascii_case(verb)))
}

pub async fn cards(
    pool: &sqlx::PgPool,
    room: &RoomKey,
    request: &PrepareContext,
    mode: Mode,
    vector: Option<&akasha::recall::QueryVector<'_>>,
) -> F<Vec<LessonCard>> {
    match (mode, vector) {
        (Mode::Work | Mode::Mixed, Some(vector)) => {
            lessons::store::cards(pool, room, request.project.as_ref(), vector)
                .await
                .map_err(sql)
        }
        _ => Ok(Vec::new()),
    }
}

fn role(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().as_str() {
        "cisma-kitten" | "faro-dragonling" | "caliper-fledgling" | "smol-scout" | "scout" => {
            Some("familiar-role:scout")
        }
        "sutura-kitten" | "talha-dragonling" | "kerf-fledgling" | "smol-executor" | "executor" => {
            Some("familiar-role:executor")
        }
        "tempera-kitten" | "crisol-dragonling" | "burr-fledgling" | "tester" => {
            Some("familiar-role:tester")
        }
        "prumo-kitten" | "fiel-dragonling" | "plumb-fledgling" | "verifier" => {
            Some("familiar-role:verifier")
        }
        "forja-kitten" | "lavra-dragonling" | "builder" => Some("familiar-role:builder"),
        _ => None,
    }
}

pub async fn lessons(
    pool: &sqlx::PgPool,
    actor: &akasha::Actor,
    name: &str,
    request: &PrepareContext,
) -> F<String> {
    let mut tx = pool.begin().await.map_err(sql)?;
    require_active_spirit(&mut *tx, actor, true).await?;
    // Interleave shared, specialist and project rows so one large family cannot
    // monopolize the frame. A multi-tag lesson is still a single row.
    let rows = sqlx::query_as::<_, (i64, String, String)>(
        "WITH candidates AS (
             SELECT id, title, body, CASE WHEN family='project' THEN 2
                    WHEN trigger_spec->'tags' ? 'familiar-role:shared' THEN 0 ELSE 1 END AS lane
             FROM lessons WHERE scope IN ('house', $1) AND authority_state='active'
               AND octet_length(title) + octet_length(body) <= $4
               AND ((family='coding' AND (trigger_spec->'tags' ? 'familiar-role:shared'
                                          OR trigger_spec->'tags' ? $2))
                    OR (family='project' AND project=$3))
         ) SELECT id, title, body FROM candidates
           ORDER BY row_number() OVER (PARTITION BY lane ORDER BY id), lane LIMIT 48",
    )
    .bind(actor.room.as_str())
    .bind(role(name))
    .bind(request.project.as_ref().map(Slug::as_str))
    .bind(i32::from(request.max_bytes.get()))
    .fetch_all(&mut *tx)
    .await
    .map_err(sql)?;
    tx.commit().await.map_err(sql)?;
    let max = usize::from(request.max_bytes.get());
    let mut rendered = PresenceFrame::room(&actor.room).render_lessons(&rows, max);
    let remaining = max.saturating_sub(rendered.len());
    let notes = familiar_continuity::render_wake_notes(
        pool,
        &actor.room,
        name,
        request.project.as_ref(),
        remaining,
    )
    .await;
    rendered.push_str(&notes);
    Ok(rendered)
}
