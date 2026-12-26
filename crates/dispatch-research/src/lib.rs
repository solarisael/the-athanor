//! GIGA and Orihon commands. The caller holds the active-spirit lock.
mod archive;
mod book;
mod candidates;

pub use archive::past;
pub use book::vault;

use dispatch_context::Context;
use protocol::{
    Failure,
    commands::research::{Command, Reply},
};

pub async fn execute(
    ctx: &Context<'_>,
    command: &Command,
    fence: &mut sqlx::Transaction<'_, sqlx::Postgres>,
) -> Result<Reply, Failure> {
    match command {
        Command::GigaCandidateList {
            state,
            before,
            limit,
        } => candidates::list(ctx, *state, *before, *limit).await,
        Command::GigaHealth {} => candidates::health(ctx).await,
        Command::GigaQueueMaintenance { operation, limit } => {
            candidates::maintain(ctx, *operation, *limit).await
        }
        Command::GigaPromote {
            candidate_id,
            note,
            target,
        } => candidates::promote(ctx, *candidate_id, note.as_ref(), target).await,
        Command::OrihonRead(read) => {
            archive::read_archive(&orihon::PgArchive::new(ctx.pool, &ctx.actor.room), read).await
        }
        Command::OrihonStatus {}
        | Command::OrihonRecord { .. }
        | Command::OrihonFoldView { .. } => {
            let room = &ctx.actor.room;
            let mode = recording::current(fence, room)
                .await
                .map_err(dispatch_context::storage)?;
            book::execute(&orihon::PgArchive::new(ctx.pool, room), room, mode, command).await
        }
    }
}
