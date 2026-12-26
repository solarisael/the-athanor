//! The library dispatcher holds the active operator fence for the supplied room.
use hearth_ids::{NonEmptyText, PositiveId, Rfc3339Timestamp, RoomKey};
use protocol::commands::library::{WorkerNotebookAppend, WorkerNotebookEntry, WorkerNotebookRead};
use sqlx::{PgPool, Row, postgres::PgRow};

fn entry_id(raw: i64) -> sqlx::Result<PositiveId> {
    PositiveId::parse(raw).map_err(|error| sqlx::Error::Decode(error.into()))
}

pub async fn append(
    pool: &PgPool,
    room: &RoomKey,
    request: &WorkerNotebookAppend,
) -> sqlx::Result<PositiveId> {
    // Lock before allocating the serial: a reader must never advance past a
    // lower entry_id that another writer to this book has not committed yet.
    let id = sqlx::query_scalar(
        "INSERT INTO worker_notebooks(room,book_id,familiar,body)
         SELECT $1,$2,$3,$4 FROM pg_advisory_xact_lock(
             hashtextextended('worker-notebook:' || $1::text || ':' || $2::text, 0))
         RETURNING entry_id",
    )
    .bind(room.as_str())
    .bind(request.book_id.as_str())
    .bind(request.familiar.as_ref().map(NonEmptyText::as_str))
    .bind(request.body.as_str())
    .fetch_one(pool)
    .await?;
    entry_id(id)
}

pub async fn read(
    pool: &PgPool,
    room: &RoomKey,
    request: &WorkerNotebookRead,
) -> sqlx::Result<(Vec<WorkerNotebookEntry>, bool)> {
    let limit = request.limit.map_or(50, |n| n.get());
    let mut entries = sqlx::query(
        "SELECT entry_id,familiar,body,created_at FROM worker_notebooks
         WHERE room=$1 AND book_id=$2 AND entry_id>$3 ORDER BY entry_id LIMIT $4",
    )
    .bind(room.as_str())
    .bind(request.book_id.as_str())
    .bind(request.after.map_or(0, PositiveId::get))
    .bind(i64::from(limit) + 1)
    .try_map(|row: PgRow| {
        Ok(WorkerNotebookEntry {
            entry_id: entry_id(row.try_get("entry_id")?)?,
            familiar: row.try_get("familiar")?,
            body: row.try_get("body")?,
            created_at: Rfc3339Timestamp::from_utc(row.try_get("created_at")?)
                .map_err(|error| sqlx::Error::Decode(error.into()))?,
        })
    })
    .fetch_all(pool)
    .await?;
    let more = entries.len() > usize::from(limit);
    entries.truncate(usize::from(limit));
    Ok((entries, more))
}
