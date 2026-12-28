//! Rooms may edit commons lessons but delete only their own.

use crate::F;
use akasha::{EmbedClient, recall::QueryVector};
use dispatch_context::{Context, Embeddings, refuse, sql, storage};
use hearth_ids::{CommonsOrRoomKey, PositiveId, Rfc3339Timestamp};
use lessons::store::{self, Lesson};
use protocol::{
    ClientCommand, Failure, FailureClass, ServerResponse,
    commands::{
        commons::{
            Command, LessonGuard, LessonTrigger, LessonUpdate, LessonView, LessonsQuery, Reply,
        },
        research,
    },
};

pub async fn query(
    ctx: &Context<'_>,
    request: &LessonsQuery,
    client: Option<&EmbedClient>,
) -> F<Reply> {
    let vector = match request.query.as_ref() {
        Some(query) => QueryVector::optional(client, query).await,
        None => None,
    };
    let page = match vector {
        Some(vector) => store::search_semantic(ctx.pool, &ctx.actor.room, request, &vector).await,
        None => store::search(ctx.pool, &ctx.actor.room, request).await,
    }
    .map_err(failure)?;
    Ok(Reply::LessonsQuery {
        lessons: page.lessons.into_iter().map(view).collect::<F<_>>()?,
        more: page.more,
    })
}

/// `remember` already has the exact committed row.
pub async fn embed_lesson(
    embeddings: Option<&Embeddings>,
    row: Lesson,
    expires_at: Option<Rfc3339Timestamp>,
) {
    if let Some(embeddings) = embeddings {
        embeddings
            .submit("Lesson", row.id, expires_at, |pool, client| async move {
                store::embed(&pool, &client, &row).await.map(|_| ())
            })
            .await;
    }
}

/// Edits and GIGA promotions return scoped identities. Refresh only after the
/// caller releases the spirit fence, including the read of the current text.
pub async fn refresh_lesson(
    ctx: &Context<'_>,
    embeddings: Option<&Embeddings>,
    reply: &ServerResponse,
) {
    let Some(embeddings) = embeddings else {
        return;
    };
    let (scope, id) = match (&ctx.frame.command, reply) {
        (
            ClientCommand::Commons(Command::LessonUpdate(request)),
            ServerResponse::Commons(Reply::LessonUpdate { lesson }),
        ) => {
            let patch = &request.patch;
            if patch.archive
                || (patch.title.is_none() && patch.rule.is_none() && patch.body.is_none())
            {
                return;
            }
            (lesson.scope.clone(), lesson.id)
        }
        (
            _,
            ServerResponse::Research(research::Reply::GigaPromote {
                record: research::PromotedRecord::Lesson { id },
                ..
            }),
        ) => (own_scope(ctx), *id),
        _ => return,
    };
    embeddings
        .submit(
            "Lesson",
            id.get(),
            ctx.frame.meta.expires_at,
            |pool, client| async move {
                if let Some(row) = store::get(&pool, &scope, id).await?
                    && row.authority_state == "active"
                {
                    store::embed(&pool, &client, &row).await?;
                }
                Ok(())
            },
        )
        .await;
}

pub async fn update(ctx: &Context<'_>, request: &LessonUpdate) -> F<Reply> {
    let lesson = store::update(ctx.pool, &own_scope(ctx), request)
        .await
        .map_err(failure)?
        .ok_or_else(no_match)?;
    Ok(Reply::LessonUpdate {
        lesson: Box::new(view(lesson)?),
    })
}

pub async fn delete(ctx: &Context<'_>, target: &LessonGuard) -> F<Reply> {
    let removed = store::delete(ctx.pool, &own_scope(ctx), target)
        .await
        .map_err(delete_failure)?;

    if !removed {
        return Err(no_match());
    }
    Ok(Reply::LessonDelete { id: target.id })
}

fn own_scope(ctx: &Context<'_>) -> CommonsOrRoomKey {
    CommonsOrRoomKey::Room(ctx.actor.room.clone())
}

fn view(row: Lesson) -> F<LessonView> {
    let metadata = row.trigger_spec.unwrap_or_default();
    Ok(LessonView {
        rule: row.rule,
        authority_state: row.authority_state,
        superseded_by: row.superseded_by,
        redirected_from: row.redirected_from,
        id: PositiveId::parse(row.id).map_err(storage)?,
        scope: CommonsOrRoomKey::parse(row.scope).map_err(storage)?,
        project: row.project,
        slug: row.slug,
        title: row.title,
        body: row.body,
        tags: metadata.tags,
        stage: metadata.stage,
        trigger: metadata.trigger.map(LessonTrigger::from),
    })
}

fn no_match() -> Failure {
    refuse(
        FailureClass::NotFound,
        "lesson_absent",
        "No matching lesson for that id, family and title. Only room-owned lessons can be deleted",
    )
}

pub(crate) fn failure(error: lessons::Error) -> Failure {
    match error {
        lessons::Error::InvalidInput(reason) => {
            refuse(FailureClass::InvalidInput, "invalid_lesson_request", reason)
        }
        lessons::Error::Storage(error) => sql(error),
        lessons::Error::Changed => refuse(
            FailureClass::Conflict,
            "lesson_changed",
            "A matched lesson changed during evaluation",
        ),
    }
}

fn delete_failure(error: sqlx::Error) -> Failure {
    match error {
        // PostgreSQL can report RESTRICT (23001) rather than FK violation (23503).
        sqlx::Error::Database(e)
            if e.constraint() == Some("lesson_trigger_events_lesson_id_fkey") =>
        {
            refuse(
                FailureClass::PreconditionFailed,
                "lesson_has_history",
                "A lesson that has fired cannot be deleted. Disarm its trigger instead",
            )
        }
        other => sql(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn driver_protocol_errors_never_reach_the_wire_as_invalid_input() {
        let driver = || sqlx::Error::Protocol("unexpected frame from db.internal".into());

        for refused in [failure(driver().into()), delete_failure(driver())] {
            assert_eq!(refused.class(), FailureClass::Internal);
            assert!(!refused.message().contains("db.internal"), "{refused}");
        }
    }
}
