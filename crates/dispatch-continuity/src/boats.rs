use dispatch_context::{Context, inactive_spirit, refuse, sql, storage};
use hearth_ids::{NonEmptyText, OperatorKey, Rfc3339Timestamp};
use origami::{Room, boats};
use protocol::{
    Failure, FailureClass,
    commands::continuity::{Boat, Reply, UnboatedMemory},
};

use crate::{date, id};

pub(crate) async fn wake(ctx: &Context<'_>) -> Result<Reply, Failure> {
    let room = room(ctx);
    let operator = &ctx.actor.operator;
    let boat = room.wake(operator).await.map_err(storage)?;
    let tail = room.unboated_tail(operator).await.map_err(storage)?;

    Ok(Reply::Wake {
        boat: boat.map(letter).transpose()?,
        unboated: tail
            .records
            .into_iter()
            .map(unboated)
            .collect::<Result<_, _>>()?,
        unboated_truncated: tail.truncated,
    })
}

pub(crate) async fn sleep(
    ctx: &Context<'_>,
    body: &NonEmptyText<65_536>,
) -> Result<Reply, Failure> {
    // The wire type counts characters; the boat's hold is measured in bytes.
    if body.as_str().len() > boats::PAPER_BOAT_MAX_BODY_BYTES {
        return Err(refuse(
            FailureClass::InvalidInput,
            "boat_too_large",
            "A paper boat holds at most 65536 UTF-8 bytes",
        ));
    }

    let receipt = room(ctx)
        .sleep(body.as_str(), Some(&ctx.actor.operator))
        .await
        .map_err(|error| match error.downcast::<sqlx::Error>() {
            // Only the operator-bound spirit lock can come back empty.
            Ok(sqlx::Error::RowNotFound) => inactive_spirit(),
            Ok(error) => sql(error),
            Err(error) => storage(error),
        })?;

    Ok(Reply::Sleep {
        memory_id: id(receipt.memory_id)?,
        outbox_id: id(receipt.outbox_id)?,
        source_path: receipt.source_path,
    })
}

fn room<'a>(ctx: &'a Context<'_>) -> Room<'a> {
    Room {
        pool: ctx.pool,
        key: &ctx.actor.room,
    }
}

fn letter(boat: boats::Boat) -> Result<Boat, Failure> {
    Ok(Boat {
        id: boat.id,
        room: boat.room,
        title: boat.title,
        body: boat.body,
        event_date: date(boat.event_date)?,
        created_at: Rfc3339Timestamp::from_utc(boat.created_at).map_err(storage)?,
        source_path: boat.source_path,
        operator: boat
            .operator_key
            .map(OperatorKey::parse)
            .transpose()
            .map_err(storage)?,
    })
}

fn unboated(memory: boats::UnboatedMemory) -> Result<UnboatedMemory, Failure> {
    Ok(UnboatedMemory {
        id: memory.id,
        title: memory.title,
        event_date: date(memory.event_date)?,
        created_at: Rfc3339Timestamp::from_utc(memory.created_at).map_err(storage)?,
    })
}
