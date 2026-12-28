//! Project identity comes from visible active lessons, never from a directory catalogue.
mod index;

use akasha::Actor;
use dispatch_context::{Context, refuse, require_active_spirit, sql, storage};
use hearth_ids::{NonEmptyText, Slug};
use jev_client::TurnJudge;
use presence::{Mode, RecallProfile};
use protocol::{
    Failure, FailureClass,
    commands::{
        PrepareContext,
        commons::{LessonSurface, Reply},
    },
};
use sqlx::PgPool;

type F<T> = Result<T, Failure>;
type Session = NonEmptyText<128>;

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Manual,
    Path,
    Prompt,
}

struct Projects<'a> {
    pool: &'a PgPool,
    actor: &'a Actor,
    session: &'a str,
    live: Vec<Slug>,
    active: Option<Slug>,
    pinned: bool,
    shown: bool,
}

impl<'a> Projects<'a> {
    async fn load(
        pool: &'a PgPool,
        actor: &'a Actor,
        session: &'a str,
        parent: Option<&Session>,
    ) -> F<Self> {
        let (names, current, pinned, shown): (Vec<String>, Option<String>, bool, bool) =
            sqlx::query_as(
                "SELECT ARRAY(SELECT DISTINCT project FROM lessons WHERE scope IN ('house',$1)
               AND authority_state='active' AND project IS NOT NULL ORDER BY project),
               p.project, coalesce(p.pinned,false), coalesce(p.shown AND p.session_id=$2,false)
             FROM (VALUES (1)) seed LEFT JOIN LATERAL (
               SELECT * FROM lesson_projects WHERE room=$1 AND session_id IN ('',$2,$3)
               ORDER BY session_id=$2 DESC, session_id<>'' DESC LIMIT 1
             ) p ON true",
            )
            .bind(actor.room.as_str())
            .bind(session)
            .bind(parent.map(Session::as_str))
            .fetch_one(pool)
            .await
            .map_err(sql)?;
        let live = names
            .into_iter()
            .map(Slug::parse)
            .collect::<Result<Vec<_>, _>>()
            .map_err(storage)?;
        let active = live
            .iter()
            .find(|p| Some(p.as_str()) == current.as_deref())
            .cloned();
        Ok(Self {
            pool,
            actor,
            session,
            live,
            active,
            pinned,
            shown,
        })
    }

    fn valid(&self, candidate: Option<&Slug>) -> Option<Slug> {
        candidate.filter(|slug| self.live.contains(slug)).cloned()
    }

    fn match_paths<'p>(&self, paths: impl IntoIterator<Item = (&'p str, bool)>) -> Option<Slug> {
        let mut fallback = None;
        for (path, is_directory) in paths {
            for part in directories(path, is_directory) {
                if let Some(project) = self.live.iter().find(|p| p.as_str() == part) {
                    return Some(project.clone());
                }
                if fallback.is_none()
                    && let Some(slug) = part.strip_suffix("-dev")
                {
                    fallback = self.live.iter().find(|p| p.as_str() == slug);
                }
            }
        }
        fallback.cloned()
    }

    fn surface(&self, surface: &LessonSurface) -> Option<Slug> {
        let LessonSurface::Tool { name, path, text } = surface else {
            return None;
        };
        if name.as_str() == "bash"
            && let Some(command) = text
            && let Some(found) = self.match_paths(command_paths(command.as_str()))
        {
            return Some(found);
        }
        let path = path.as_ref()?.as_str();
        if path.ends_with('/') && !matches!(name.as_str(), "read" | "edit" | "write" | "ast_edit") {
            return None;
        }
        self.match_paths([(path, false)])
    }

    async fn save(&mut self, next: Option<Slug>, source: Source) -> F<()> {
        let pin = source == Source::Manual && next.is_some();
        let mut tx = self.pool.begin().await.map_err(sql)?;
        require_active_spirit(&mut *tx, self.actor, true).await?;
        // A delayed classifier must not overwrite a pin or tool switch that
        // arrived while the provider was answering. Never hold a lock over HTTP.
        let saved = sqlx::query(
            "INSERT INTO lesson_projects AS p(room, session_id, project, pinned) VALUES ($1,$2,$3,$4)
             ON CONFLICT (room,session_id) DO UPDATE SET project=excluded.project, pinned=excluded.pinned,
               shown=p.shown AND p.project IS NOT DISTINCT FROM excluded.project
             WHERE $5 OR (NOT p.pinned AND p.project IS NOT DISTINCT FROM $6)
                OR (p.project IS NOT NULL AND NOT EXISTS (
                    SELECT FROM lessons WHERE scope IN ('house',$1) AND project=p.project AND authority_state='active'))",
        ).bind(self.actor.room.as_str()).bind(self.session).bind(next.as_ref().map(Slug::as_str))
            .bind(pin).bind(source != Source::Prompt).bind(self.active.as_ref().map(Slug::as_str))
            .execute(&mut *tx).await.map_err(sql)?;
        tx.commit().await.map_err(sql)?;
        if saved.rows_affected() == 0 {
            *self = Self::load(self.pool, self.actor, self.session, None).await?;
            return Ok(());
        }
        self.shown &= self.active == next;
        self.active = next;
        self.pinned = pin;
        Ok(())
    }

    async fn choose(&self, query: &str, judge: Option<&mut TurnJudge<'_>>) -> Option<Slug> {
        if self.pinned && self.active.is_some() {
            return self.active.clone();
        }
        let mut found = self.live.iter().filter(|slug| {
            query
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
                .any(|word| word.eq_ignore_ascii_case(slug.as_str()))
        });
        let first = found.next();
        if found.next().is_none()
            && let Some(slug) = first.or(self.active.as_ref())
        {
            return Some(slug.clone());
        }
        let Some(judge) = judge else {
            return self.active.clone();
        };
        let answer = judge.project(query, &self.live, self.active.as_ref()).await;
        match answer.as_deref() {
            Some("none") => None,
            Some("same") | None => self.active.clone(),
            Some(slug) => self.live.iter().find(|p| p.as_str() == slug).cloned(),
        }
    }
}

fn directories(path: &str, is_directory: bool) -> impl Iterator<Item = &str> {
    // URI authorities and untyped leaf names are not repository directories.
    let path = path.split_once("://").map_or(path, |(_, remote)| {
        remote.find('/').map_or("", |root| &remote[root..])
    });
    strip_home(path)
        .rsplit(['/', '\\'])
        .skip(usize::from(!is_directory))
}

fn strip_home(path: &str) -> &str {
    // The account name is not a project; the same name deeper in the path can be.
    let mut parts = path.splitn(4, ['/', '\\']);
    let home = match (parts.next(), parts.next()) {
        (Some(""), Some("home" | "Users")) => true,
        (Some(drive), Some("Users")) => {
            matches!(drive.as_bytes(), [b'A'..=b'Z' | b'a'..=b'z', b':'])
        }
        _ => false,
    };
    if home && parts.next().is_some_and(|user| !user.is_empty()) {
        parts.next().unwrap_or_default()
    } else {
        path
    }
}

fn command_paths(command: &str) -> impl Iterator<Item = (&str, bool)> {
    command
        .split([';', '|', '&', '(', ')', '<', '>', '`', '\n'])
        .flat_map(|statement| {
            let words = statement.split_whitespace();
            let ssh = words.clone().next() == Some("ssh");
            let mut next_is_directory = false;

            words.enumerate().filter_map(move |(index, word)| {
                // A directory operand need not have a trailing separator, including over SSH.
                if word == "-C"
                    || (index == 0 && word == "cd")
                    || (ssh && matches!(word, "'cd" | "\"cd"))
                {
                    next_is_directory = true;
                    return None;
                }
                if next_is_directory && word == "--" {
                    return None;
                }
                let is_directory = std::mem::take(&mut next_is_directory);
                let path = word
                    .split_once('=')
                    .filter(|(key, _)| !key.contains(['/', '\\']))
                    .map_or(word, |(_, value)| value)
                    .trim_matches(['\'', '"']);
                (is_directory || path.contains(['/', '\\'])).then_some((path, is_directory))
            })
        })
}

/// Read the live completion set, or pin/clear a selection after validation.
pub async fn status(
    ctx: &Context<'_>,
    session: Option<&Session>,
    change: Option<Option<&Slug>>,
) -> F<Reply> {
    let mut state = Projects::load(
        ctx.pool,
        ctx.actor,
        session.map_or("", Session::as_str),
        None,
    )
    .await?;
    if let Some(project) = change {
        if project.is_some() && state.valid(project).is_none() {
            return Err(refuse(
                FailureClass::InvalidInput,
                "unknown_project",
                "Choose a live lesson project",
            ));
        }
        state.save(project.cloned(), Source::Manual).await?;
    }
    Ok(Reply::ActiveProject {
        active_project: state.active,
        projects: state.live,
    })
}

/// One adapter call can name several remote repositories. Keep adjacent pieces
/// together for the matcher, and latch only the last project actually touched.
pub async fn groups<'s>(
    ctx: &Context<'_>,
    session: &Session,
    parent: Option<&Session>,
    project: Option<&Slug>,
    surfaces: &'s [LessonSurface],
) -> F<Vec<(Option<Slug>, &'s [LessonSurface])>> {
    let mut state = Projects::load(ctx.pool, ctx.actor, session.as_str(), parent).await?;
    let cwd = state.valid(project);
    let mut result = Vec::new();
    let mut current = state.active.clone();
    let mut start = 0;
    for (index, surface) in surfaces.iter().enumerate() {
        if let Some(next) = state.surface(surface).or_else(|| cwd.clone())
            && Some(&next) != current.as_ref()
        {
            if start < index {
                result.push((current, &surfaces[start..index]));
            }
            current = Some(next);
            start = index;
        }
    }
    if current != state.active {
        state.save(current.clone(), Source::Path).await?;
    }
    result.push((current, &surfaces[start..]));
    Ok(result)
}

/// Tell Auto whether a project is active before asking it to judge the turn.
/// Workers inherit the selection without personal judgment or a write.
pub async fn prepare(
    pool: &PgPool,
    actor: &Actor,
    request: &mut PrepareContext,
    profile: &mut RecallProfile,
    judge: &mut Option<TurnJudge<'_>>,
) -> F<String> {
    let plan = profile.plan(request.query.as_str());
    if plan.mode == Mode::Quiet || (request.familiar.is_none() && plan.limit() == 0) {
        return Ok(String::new());
    }
    require_active_spirit(pool, actor, false).await?;
    let session = request.session_id.as_ref().map_or("", Session::as_str);
    let mut state = Projects::load(pool, actor, session, None).await?;
    let cwd = state.valid(request.project.as_ref());
    if request.familiar.is_some() {
        // A familiar can have notes for a project with no lessons yet.
        request.project = request.project.take().or(state.active);
        return Ok(String::new());
    }
    profile.active_project = cwd.is_some() || state.active.is_some();
    jev_client::apply_mode(judge, profile, request.query.as_str()).await;
    let mode = profile.plan(request.query.as_str()).mode;
    if mode == Mode::Quiet {
        return Ok(String::new());
    }
    let work = matches!(mode, Mode::Work | Mode::Mixed);
    let (next, source) = match cwd {
        Some(project) => (Some(project), Source::Path),
        None => (
            state
                .choose(
                    request.query.as_str(),
                    if work { judge.as_mut() } else { None },
                )
                .await,
            Source::Prompt,
        ),
    };
    if next != state.active {
        state.save(next, source).await?;
    }
    let index = if work {
        state.index(usize::from(request.max_bytes.get())).await?
    } else {
        String::new()
    };
    request.project = state.active;
    Ok(index)
}
