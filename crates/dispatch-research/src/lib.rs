//! GIGA and Orihon commands. The caller holds the active-spirit lock.
mod archive;
mod candidates;

pub use archive::read_archive;

use dispatch_context::Context;
use protocol::{
    Failure,
    commands::research::{Command, Reply},
};

pub async fn execute(ctx: &Context<'_>, command: &Command) -> Result<Reply, Failure> {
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
            read_archive(&orihon::PgArchive::new(ctx.pool, &ctx.actor.room), read).await
        }
    }
}
