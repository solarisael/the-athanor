use dispatch_context::{Context, inactive_spirit, refuse, sql};
use hearth_ids::{NonEmptyText, PositiveId};
use memory_threads::{Error, Joined, Left, ThreadKey};
use protocol::{
    Failure, FailureClass,
    commands::continuity::{Reply, ThreadedMemory, UnthreadedMemory},
};

use crate::id;

pub(crate) async fn join(
    ctx: &Context<'_>,
    thread: &ThreadKey,
    memory_ids: &[PositiveId],
) -> Result<Reply, Failure> {
    let joined = memory_threads::join(ctx.pool, ctx.actor, thread, memory_ids)
        .await
        .map_err(failure)?;

    Ok(Reply::ThreadMemories {
        thread: thread.as_str().to_owned(),
        memories: joined.into_iter().map(threaded).collect::<Result<_, _>>()?,
    })
}

pub(crate) async fn leave(
    ctx: &Context<'_>,
    thread: &ThreadKey,
    reason: &NonEmptyText<500>,
    memory_ids: &[PositiveId],
) -> Result<Reply, Failure> {
    let left = memory_threads::leave(ctx.pool, ctx.actor, thread, memory_ids, reason)
        .await
        .map_err(failure)?;

    Ok(Reply::UnthreadMemories {
        thread: thread.as_str().to_owned(),
        reason: reason.as_str().to_owned(),
        memories: left.into_iter().map(unthreaded).collect::<Result<_, _>>()?,
    })
}

fn threaded(memory: Joined) -> Result<ThreadedMemory, Failure> {
    Ok(ThreadedMemory {
        id: id(memory.memory_id)?,
        title: memory.title,
        already_member: memory.already_member,
        linked_after: memory.linked_after.map(id).transpose()?,
    })
}

fn unthreaded(memory: Left) -> Result<UnthreadedMemory, Failure> {
    Ok(UnthreadedMemory {
        id: id(memory.memory_id)?,
        title: memory.title,
        was_member: memory.was_member,
        relinked_to: memory.relinked_to.map(id).transpose()?,
        relinked_successors: memory
            .relinked_successors
            .into_iter()
            .map(id)
            .collect::<Result<_, _>>()?,
    })
}

fn failure(error: Error) -> Failure {
    match error {
        Error::InactiveRoom => inactive_spirit(),
        Error::UnavailableMemory => refuse(
            FailureClass::NotFound,
            "memory_unavailable",
            "A listed memory is not available in this room",
        ),
        Error::NoMemories => refuse(
            FailureClass::InvalidInput,
            "memories_required",
            "List at least one memory",
        ),
        Error::Sql(error) => sql(error),
    }
}
