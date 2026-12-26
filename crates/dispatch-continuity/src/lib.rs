//! Continuity doors: paper boats, the Anamnesis Cabinet, and memory threads.

mod boats;
mod cabinet;
mod threads;

use hearth::{StateAtom, machines::authority::RecordAuthority};
use protocol::server::{Direction, ThreadNeighbor};
use std::collections::HashMap;

pub fn by_memory(
    rows: Vec<memory_threads::Neighbor>,
) -> Result<HashMap<i64, Vec<ThreadNeighbor>>, Failure> {
    let mut grouped = HashMap::<i64, Vec<ThreadNeighbor>>::new();
    for row in rows {
        let direction = match row.direction {
            memory_threads::Direction::Previous => Direction::Previous,
            memory_threads::Direction::Next => Direction::Next,
        };
        grouped
            .entry(row.memory_id)
            .or_default()
            .push(ThreadNeighbor {
                thread: row.thread,
                direction,
                neighbor_id: id(row.neighbor_id)?,
                title: row.title,
                excerpt: row.excerpt,
                authority_state: RecordAuthority::parse(&row.authority_state)
                    .ok_or_else(|| storage("invalid memory authority"))?,
                superseded_by: row.superseded_by.map(id).transpose()?,
            });
    }
    Ok(grouped)
}

use chrono::NaiveDate;
use dispatch_context::{Context, storage};
use hearth_ids::{CalendarDate, PositiveId};
use protocol::{
    Failure,
    commands::continuity::{Command, Reply},
};

pub async fn execute(ctx: &Context<'_>, command: &Command) -> Result<Reply, Failure> {
    match command {
        Command::AnamnesisRead { mode, query, limit } => {
            cabinet::read(ctx, *mode, query.as_ref(), *limit).await
        }
        Command::AnamnesisWrite(write) => cabinet::write(ctx, write).await,
        Command::ThreadMemories { thread, memory_ids } => {
            threads::join(ctx, thread, memory_ids).await
        }
        Command::UnthreadMemories {
            thread,
            reason,
            memory_ids,
        } => threads::leave(ctx, thread, reason, memory_ids).await,
        Command::Wake { session } => boats::wake(ctx, session.as_ref()).await,
        Command::Sleep { body } => boats::sleep(ctx, body).await,
    }
}

fn id(raw: i64) -> Result<PositiveId, Failure> {
    PositiveId::parse(raw).map_err(storage)
}

fn date(raw: Option<NaiveDate>) -> Result<Option<CalendarDate>, Failure> {
    raw.map(|day| CalendarDate::parse(&day.to_string()).map_err(storage))
        .transpose()
}
