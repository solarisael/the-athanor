//! Hallway access, lesson registry and lesson evaluation doors.
//! None of these commands moves a state machine, so nothing here reaches Insula.
mod evaluation;
mod halls;
mod registry;
mod structure;

use dispatch_context::Context;
use protocol::{
    Failure,
    commands::commons::{Command, Reply},
};

type F<T> = Result<T, Failure>;

pub use registry::{embed_lesson, refresh_lesson};
pub use structure::structural_check;

/// The caller holds the active operator binding until this returns.
pub async fn execute(
    ctx: &Context<'_>,
    command: &Command,
    client: Option<&akasha::EmbedClient>,
) -> F<Reply> {
    let room = origami::Room {
        pool: ctx.pool,
        key: &ctx.actor.room,
    };

    match command {
        Command::HallwayCreate(request) => halls::create(&room, request).await,
        Command::HallwayJoin { hallway } => halls::join(&room, hallway).await,
        Command::HallwayRead(request) => halls::read(&room, request).await,
        Command::HallwayInbox {} => halls::inbox(&room).await,
        Command::HallwayKnockPolicySet { from_room, allow } => {
            halls::set_knock_policy(&room, from_room, *allow).await
        }
        Command::LessonsQuery(request) => registry::query(ctx, request, client).await,
        Command::LessonUpdate(request) => registry::update(ctx, request).await,
        Command::LessonDelete(target) => registry::delete(ctx, target).await,
        Command::StructuralCheck(request) => structural_check(request).await,
        Command::LessonsEvaluate {
            session_id,
            project,
            surfaces,
        } => evaluation::evaluate(ctx, session_id.as_str(), project.as_ref(), surfaces).await,
    }
}
