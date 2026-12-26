//! Mode-sensitive operations hold the room's settings lock through the last write.
use crate::archive::read_archive;
use chrono::{DateTime, Utc};
use dispatch_context::{refuse, storage};
use hearth::machines::orihon::OrihonMode;
use hearth_ids::{Rfc3339Timestamp, RoomKey, Sha256Hex};
use orihon::{Archive, FileArchive};
use orihon_fold::{ExtractiveCondenser, FoldView, Record, Refusal, Turn, fold_view, record_unit};
use orihon_pickup::wire;
use protocol::{
    Failure, FailureClass,
    commands::research::{Command, OrihonSpan, Reply},
};

pub async fn vault(
    archive: &FileArchive,
    modes: &recording::ModeLog,
    room: &RoomKey,
    command: &Command,
) -> Result<Reply, Failure> {
    match command {
        Command::OrihonRead(read) if crate::read_book_id(read).is_none() => {
            read_archive(archive, read).await
        }
        Command::OrihonStatus {} => {
            let guard = modes.lock().await.map_err(storage)?;
            let since = modes.since(&guard).await.map_err(storage)?;
            status(guard.mode(), since)
        }
        Command::OrihonRecord { book_id: None, .. }
        | Command::OrihonFoldView { book_id: None, .. } => {
            let guard = modes.lock().await.map_err(storage)?;
            execute(archive, room, guard.mode(), command).await
        }
        _ => Err(postgres_required()),
    }
}

fn postgres_required() -> Failure {
    refuse(
        FailureClass::Configuration,
        "postgres_required",
        "This command requires a Postgres House",
    )
}

pub(super) fn status(mode: OrihonMode, since: Option<DateTime<Utc>>) -> Result<Reply, Failure> {
    Ok(Reply::OrihonStatus {
        mode,
        since: since
            .map(Rfc3339Timestamp::from_utc)
            .transpose()
            .map_err(storage)?,
    })
}

fn recorded(receipt: Record) -> Result<Reply, Failure> {
    Ok(Reply::OrihonRecord {
        seq: receipt.seq,
        digest: Sha256Hex::parse(receipt.digest).map_err(storage)?,
        folded_nodes: receipt.folded_nodes,
        replayed: receipt.replayed,
    })
}

fn shown(view: FoldView) -> Result<Reply, Failure> {
    Ok(Reply::OrihonFoldView {
        view_mode: view.view_mode,
        end: view.end,
        cut: view.cut,
        prefix: view.prefix,
        tail: view
            .tail
            .into_iter()
            .map(wire)
            .collect::<Result<_, _>>()
            .map_err(storage)?,
        folded_spans: view
            .folded_spans
            .into_iter()
            .map(|span| OrihonSpan {
                level: span.level(),
                first: span.first(),
                last: span.last(),
            })
            .collect(),
        transitions: u32::try_from(view.transitions.len()).map_err(storage)?,
    })
}

pub(super) async fn execute(
    archive: &impl Archive,
    room: &RoomKey,
    mode: OrihonMode,
    command: &Command,
) -> Result<Reply, Failure> {
    match command {
        Command::OrihonRecord { text, origin, .. } => {
            let turn = Turn {
                text: text.as_str(),
                origin: origin.as_ref(),
            };
            let receipt = record_unit(archive, mode, turn, &ExtractiveCondenser)
                .await
                .map_err(|error| match error.downcast_ref::<Refusal>() {
                    Some(Refusal::RecordingOff) => refuse(
                        FailureClass::PreconditionFailed,
                        "orihon_off",
                        "orihon recording is off",
                    ),
                    _ => refuse(
                        FailureClass::OutcomeUnknown,
                        "orihon_record_failed",
                        "Check the archive before retrying this turn",
                    ),
                })?;
            recorded(receipt)
        }
        Command::OrihonFoldView {
            budget_bytes,
            target_bytes,
            tail_units,
            ..
        } => {
            if target_bytes > budget_bytes {
                return Err(refuse(
                    FailureClass::InvalidInput,
                    "invalid_fold_budget",
                    "Fold target exceeds budget",
                ));
            }
            if mode != OrihonMode::Fold {
                return Err(refuse(
                    FailureClass::PreconditionFailed,
                    "orihon_not_in_fold_mode",
                    "Orihon is not in fold mode",
                ));
            }

            let view = fold_view(
                archive,
                room.as_str(),
                budget_bytes.get() as usize,
                target_bytes.get() as usize,
                usize::from(tail_units.get()),
            )
            .await
            .map_err(|error| match error.downcast_ref::<Refusal>() {
                Some(Refusal::TailTooLarge) => refuse(
                    FailureClass::PreconditionFailed,
                    "orihon_tail_too_large",
                    "Request fewer tail units",
                ),
                _ => storage(error),
            })?;
            shown(view)
        }
        _ => Err(postgres_required()),
    }
}

pub(super) async fn record_task(
    pool: &sqlx::PgPool,
    room: &RoomKey,
    book_id: &str,
    turn: Turn<'_>,
    retain: Option<bool>,
) -> Result<Reply, Failure> {
    let receipt = worker_store::task_orihon::record(
        pool,
        room,
        book_id,
        turn,
        worker_store::task_orihon::DEFAULT_FOLD_THRESHOLD,
        retain,
    )
    .await
    .map_err(|_| {
        refuse(
            FailureClass::OutcomeUnknown,
            "task_orihon_record_failed",
            "Check the task archive before retrying this turn",
        )
    })?;
    recorded(receipt)
}

pub(super) async fn fold_task(
    pool: &sqlx::PgPool,
    room: &RoomKey,
    book_id: &str,
    budget_bytes: std::num::NonZeroU32,
    target_bytes: std::num::NonZeroU32,
    tail_units: std::num::NonZeroU16,
) -> Result<Reply, Failure> {
    if target_bytes > budget_bytes {
        return Err(refuse(
            FailureClass::InvalidInput,
            "invalid_fold_budget",
            "Fold target exceeds budget",
        ));
    }
    let view = worker_store::task_orihon::view(
        pool,
        room,
        book_id,
        budget_bytes.get() as usize,
        target_bytes.get() as usize,
        usize::from(tail_units.get()),
    )
    .await
    .map_err(|error| match error.downcast_ref::<Refusal>() {
        Some(Refusal::TailTooLarge) => refuse(
            FailureClass::PreconditionFailed,
            "orihon_tail_too_large",
            "Request fewer tail units",
        ),
        _ => storage(error),
    })?;
    shown(view)
}
