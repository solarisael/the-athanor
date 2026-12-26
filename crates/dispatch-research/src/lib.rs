//! GIGA, Orihon, task-bounded kitten Orihon, and familiar proposal doors.
mod archive;
mod book;
mod candidates;

pub use archive::past;
pub use book::vault;

use dispatch_context::{Context, storage};
use familiar_continuity::Error as FamiliarError;
use orihon_fold::Turn;
use protocol::{
    Failure,
    commands::research::{Command, OrihonRead, Reply},
};
use worker_store::task_orihon;

fn read_book_id(read: &OrihonRead) -> Option<&str> {
    match read {
        OrihonRead::Search { book_id, .. }
        | OrihonRead::Range { book_id, .. }
        | OrihonRead::Unfold { book_id, .. }
        | OrihonRead::View { book_id, .. }
        | OrihonRead::Recent { book_id, .. } => book_id.as_ref().map(|b| b.as_str()),
    }
}

pub async fn execute(
    ctx: &Context<'_>,
    command: &Command,
    fence: &mut sqlx::Transaction<'_, sqlx::Postgres>,
) -> Result<Reply, Failure> {
    let room = &ctx.actor.room;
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
        Command::OrihonRead(read) => match read_book_id(read) {
            Some(book_id) => {
                let task = task_orihon::TaskArchive::new(ctx.pool, room, book_id);
                let snapshot = task.snapshot().await.map_err(storage)?;
                archive::read_archive(&snapshot, read).await
            }
            None => archive::read_archive(&orihon::PgArchive::new(ctx.pool, room), read).await,
        },
        Command::OrihonRecord {
            text,
            book_id: Some(book_id),
            retain,
            origin,
        } => {
            let turn = Turn {
                text: text.as_str(),
                origin: origin.as_ref(),
            };
            book::record_task(ctx.pool, room, book_id.as_str(), turn, *retain).await
        }
        Command::OrihonFoldView {
            budget_bytes,
            target_bytes,
            tail_units,
            book_id: Some(book_id),
        } => {
            book::fold_task(
                ctx.pool,
                room,
                book_id.as_str(),
                *budget_bytes,
                *target_bytes,
                *tail_units,
            )
            .await
        }
        Command::OrihonStatus {} => {
            let mode = recording::current(fence, room).await.map_err(storage)?;
            let since = recording::since(fence, room).await.map_err(storage)?;
            book::status(mode, since)
        }
        Command::OrihonRecord { .. } | Command::OrihonFoldView { .. } => {
            let mode = recording::current(fence, room).await.map_err(storage)?;
            book::execute(&orihon::PgArchive::new(ctx.pool, room), room, mode, command).await
        }
        Command::TaskOrihonSweep {} => {
            let swept = task_orihon::sweep_expired(ctx.pool, room)
                .await
                .map_err(storage)?;
            Ok(Reply::TaskOrihonSweep { swept })
        }
        Command::FamiliarPropose(proposal) => {
            let (candidate_id, remaining_for_book) = familiar_continuity::propose_candidate(
                ctx.pool,
                room,
                proposal.familiar_id.as_str(),
                proposal.book_id.as_str(),
                proposal.summary.as_str(),
                proposal.project.as_ref(),
                proposal.evidence.as_ref().map(|e| e.as_str()),
            )
            .await
            .map_err(FamiliarError::failure)?;
            Ok(Reply::FamiliarPropose {
                candidate_id,
                remaining_for_book,
            })
        }
    }
}
