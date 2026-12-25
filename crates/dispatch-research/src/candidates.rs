//! Room-scoped GIGA operations. Promotion binds the authenticated operator, never a wire field.
use akasha::{Actor, remember};
use dispatch_context::{Context, inactive_spirit, refuse, storage};
use giga::{Error, MemoryWriter, Promotion, PromotionReceipt, Scope, Store};
use hearth::machines::giga::GigaReviewState;
use hearth_ids::{
    CommonsOrRoomKey, NonEmptyText, OperatorKey, PositiveId, RoomKey, VisibilityScope,
};
use protocol::{
    Failure, FailureClass,
    commands::{
        memory::LessonWrite,
        research::{GigaCandidate, PromotedRecord, PromotionTarget, QueueOperation, Reply},
    },
};
use sqlx::PgConnection;
use std::num::NonZeroU16;

const MAX_ROWS: NonZeroU16 = NonZeroU16::MIN.saturating_add(99);
const DEFAULT_ROWS: NonZeroU16 = NonZeroU16::MIN.saturating_add(49);

pub(crate) async fn list(
    ctx: &Context<'_>,
    state: Option<GigaReviewState>,
    before: Option<PositiveId>,
    limit: Option<NonZeroU16>,
) -> Result<Reply, Failure> {
    let candidates = Store::new(ctx.pool.clone())
        .candidates(
            Scope::Room(&ctx.actor.room),
            state,
            before,
            limit.unwrap_or(DEFAULT_ROWS),
        )
        .await
        .map_err(failure)?
        .into_iter()
        .map(|row| GigaCandidate {
            candidate_id: row.id,
            event_id: row.event_id,
            summary: row.summary,
            proof_ids: row.proof_ids,
            state: row.state,
        })
        .collect();

    Ok(Reply::GigaCandidateList { candidates })
}

pub(crate) async fn health(ctx: &Context<'_>) -> Result<Reply, Failure> {
    let health = Store::new(ctx.pool.clone())
        .health(Scope::Room(&ctx.actor.room))
        .await
        .map_err(failure)?;

    Ok(Reply::GigaHealth {
        backlog: health.backlog,
        dead_letter: health.dead_letter,
        failure_streak: health.failure_streak,
        oldest_age_secs: health.oldest_age,
    })
}

pub(crate) async fn maintain(
    ctx: &Context<'_>,
    operation: QueueOperation,
    limit: Option<NonZeroU16>,
) -> Result<Reply, Failure> {
    let store = Store::new(ctx.pool.clone());
    let scope = Scope::Room(&ctx.actor.room);
    let eligible = store
        .list_purgable(scope, limit.unwrap_or(MAX_ROWS).min(MAX_ROWS))
        .await
        .map_err(failure)?;

    let deleted = match operation {
        QueueOperation::Check => 0,
        QueueOperation::Purge => store.maintain(scope, &eligible).await.map_err(failure)?,
    };

    Ok(Reply::GigaQueueMaintenance { eligible, deleted })
}

pub(crate) async fn promote(
    ctx: &Context<'_>,
    candidate_id: PositiveId,
    note: Option<&NonEmptyText<2_048>>,
    target: &PromotionTarget,
) -> Result<Reply, Failure> {
    let (review, receipt) = Store::new(ctx.pool.clone())
        .promote(
            &ctx.actor.room,
            &ctx.actor.operator,
            candidate_id,
            note,
            &promotion(target),
            &Writer,
        )
        .await
        .map_err(failure)?;

    ctx.record(&[review.transition]).await?;

    let record = match receipt {
        PromotionReceipt::Memory(id) => PromotedRecord::Memory { id },
        PromotionReceipt::Lesson(id) => PromotedRecord::Lesson { id },
    };
    Ok(Reply::GigaPromote {
        candidate_id,
        record,
    })
}

fn promotion(target: &PromotionTarget) -> Promotion {
    match target.clone() {
        PromotionTarget::Memory { title, body } => Promotion::Memory { title, body },
        PromotionTarget::CodingLesson {
            slug,
            title,
            body,
            tags,
        } => Promotion::Lesson(LessonWrite::Coding {
            slug,
            title,
            body,
            tags,
        }),
        PromotionTarget::ProjectLesson {
            project,
            slug,
            title,
            body,
        } => Promotion::Lesson(LessonWrite::Project {
            project,
            slug,
            title,
            body,
        }),
    }
}

struct Writer;

impl MemoryWriter for Writer {
    async fn write_memory(
        &self,
        db: &mut PgConnection,
        room: &RoomKey,
        operator: &OperatorKey,
        title: &NonEmptyText<240>,
        body: &NonEmptyText<65536>,
    ) -> Result<PositiveId, Error> {
        let actor = Actor {
            room: room.clone(),
            operator: operator.clone(),
        };
        remember::insert(db, &actor, title, body, VisibilityScope::Private {}, None)
            .await
            .map_err(|error| match error {
                akasha::Error::Sql(sqlx::Error::RowNotFound) => Error::InactiveSpirit,
                akasha::Error::Sql(error) => Error::Storage(error),
                _ => Error::InvalidState,
            })
    }

    async fn write_lesson(
        &self,
        db: &mut PgConnection,
        room: &RoomKey,
        lesson: &LessonWrite,
    ) -> Result<PositiveId, Error> {
        let scope = CommonsOrRoomKey::Room(room.clone());
        let row = lessons::store::write(db, &scope, lesson)
            .await
            .map_err(|error| match error {
                // The upsert returns no row when another project owns the slug.
                sqlx::Error::RowNotFound => Error::InvalidInput,
                error => Error::Storage(error),
            })?;
        PositiveId::parse(row.id).map_err(|_| Error::InvalidState)
    }
}

fn failure(error: Error) -> Failure {
    match error {
        Error::NotFound => refuse(
            FailureClass::NotFound,
            "candidate_absent",
            "No promotable candidate with this ID in the room",
        ),
        Error::IllegalTransition { .. } => refuse(
            FailureClass::IllegalTransition,
            "invalid_transition",
            "This candidate has already been settled",
        ),
        Error::InactiveSpirit => inactive_spirit(),
        Error::InvalidInput => refuse(
            FailureClass::Conflict,
            "lesson_exists",
            "Another project already uses this lesson slug",
        ),
        other => storage(other),
    }
}
