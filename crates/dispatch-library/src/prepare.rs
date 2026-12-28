//! Select the evidence source before doing any personal retrieval.
use crate::F;
use dispatch_context::{require_active_spirit, sql, storage};
use hearth_ids::{HarnessSession, RoomKey};
use jev_client::TurnJudge;
use orihon::Entry;
use presence::{
    FamiliarLesson, LessonCard, Mode, PastTurn, PresenceFrame, RecallProfile, recall::Intent,
};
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

    pub fn reserve_index(&mut self, index: String) {
        let remaining = usize::from(self.rest.max_bytes.get()) - index.len();
        self.rest.max_bytes = NonZeroU16::new(remaining as u16).unwrap_or(self.rest.max_bytes);
        self.section.insert_str(0, &index);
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

pub fn intent(request: &PrepareContext, profile: &mut RecallProfile) {
    if let (None, None) = (&request.familiar, profile.requested)
        && (request.stage.is_some() || task_request(request.query.as_str()))
    {
        profile.intent = Intent::TechnicalProject;
    }
}

pub async fn context<'a, 'j, FL, FR, FP>(
    room: &RoomKey,
    request: &'a PrepareContext,
    profile: RecallProfile,
    jev: Option<TurnJudge<'j>>,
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
fn task_request(query: &str) -> bool {
    const TASKS: &[&str] = &[
        "build",
        "code",
        "design",
        "draft",
        "edit",
        "fix",
        "investigate",
        "make",
        "patch",
        "review",
        "rewrite",
        "test",
        "verify",
        "write",
    ];
    const TECHNICAL: &[&str] = &[
        "codebase",
        "compiler",
        "debug",
        "diff",
        "implement",
        "migration",
        "optimize",
        "project",
        "refactor",
        "repo",
        "repository",
        "tests",
        "workspace",
    ];
    let query = query.to_ascii_lowercase();
    let words = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty());

    if query.split_whitespace().any(code_reference)
        || words.clone().any(|word| TECHNICAL.contains(&word))
    {
        return true;
    }

    // Allow a conversational preamble, but don't mistake "my driving test" for a request.
    let mut imperative = true;
    let mut previous = "";

    for word in words.take(10) {
        if imperative && TASKS.contains(&word) {
            return true;
        }

        imperative = match word {
            "we" | "you" => ["can", "could", "should", "will", "would"].contains(&previous),
            "s" => previous == "let",
            _ => ["go", "gotta", "hey", "lets", "now", "please", "to"].contains(&word),
        };
        previous = word;
    }

    false
}

fn code_reference(token: &str) -> bool {
    const EXTENSIONS: &[&str] = &[
        "astro", "svelte", "jsonc", "kdl", "prisma", "c", "cpp", "cs", "css", "go", "h", "html",
        "java", "js", "json", "jsx", "md", "mjs", "py", "rb", "rs", "sh", "sql", "toml", "ts",
        "tsx", "yaml", "yml",
    ];
    let token = token.trim_matches(['`', '"', '\'', ',', '.', '?', '!']);

    token.contains("::")
        || token.contains("()")
        || token.split_once('_').is_some_and(|(head, tail)| {
            head.ends_with(char::is_alphabetic) && tail.starts_with(char::is_alphabetic)
        })
        || ["src/", "crates/", "tests/", "./", "../", "/"]
            .iter()
            .any(|prefix| token.starts_with(prefix))
        || token
            .rsplit_once('.')
            .is_some_and(|(_, ext)| EXTENSIONS.contains(&ext.split(':').next().unwrap_or_default()))
}

pub async fn cards(
    pool: &sqlx::PgPool,
    actor: &akasha::Actor,
    request: &PrepareContext,
    mode: Mode,
    vector: Option<&akasha::recall::QueryVector<'_>>,
) -> F<Vec<LessonCard>> {
    if !matches!(mode, Mode::Work | Mode::Mixed) {
        return Ok(Vec::new());
    }

    let rows = turn_lessons(pool, actor, request, vector).await?;

    Ok(rows.into_iter().map(|r| (r.id, r.title, r.rule)).collect())
}

async fn turn_lessons(
    pool: &sqlx::PgPool,
    actor: &akasha::Actor,
    request: &PrepareContext,
    vector: Option<&akasha::recall::QueryVector<'_>>,
) -> F<Vec<lessons::store::TurnLesson>> {
    let mut tx = pool.begin().await.map_err(sql)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *tx)
        .await
        .map_err(sql)?;
    require_active_spirit(&mut *tx, actor, true).await?;

    let rows = lessons::store::turn_lessons(&mut tx, &actor.room, request, vector)
        .await
        .map_err(sql)?;
    tx.commit().await.map_err(sql)?;

    Ok(rows)
}

pub async fn lessons(
    pool: &sqlx::PgPool,
    actor: &akasha::Actor,
    name: &str,
    request: &PrepareContext,
    client: Option<&akasha::EmbedClient>,
) -> F<String> {
    let vector = akasha::recall::QueryVector::optional(client, &request.query).await;
    let rows = turn_lessons(pool, actor, request, vector.as_ref()).await?;

    let max = usize::from(request.max_bytes.get());
    let note_budget = if rows.is_empty() { max } else { max / 2 };
    let notes = familiar_continuity::render_wake_notes(
        pool,
        &actor.room,
        name,
        request.project.as_ref(),
        note_budget,
    )
    .await;
    let groups = rows.iter().take_while(|r| r.first_in_group).count();
    let lessons = rows.iter().map(|r| FamiliarLesson {
        id: r.id,
        title: &r.title,
        body: r.body.as_deref(),
        rule: r.rule.as_deref(),
    });
    let mut rendered =
        PresenceFrame::room(&actor.room).render_lessons(lessons, groups, max - notes.len());
    rendered.push_str(&notes);

    Ok(rendered)
}
