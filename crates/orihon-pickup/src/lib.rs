//! What a room said last, and who said it. A session that starts in another harness continues from here.
mod excerpt;
mod tail;

pub use excerpt::{excerpts, section};
pub use tail::{WINDOW, recent, unheard};

use anyhow::Result;
use chrono::{DateTime, TimeDelta, Utc};
use hearth::machines::orihon::OrihonMode;
use hearth_ids::{HarnessSession, OperatorKey, Rfc3339Timestamp, RoomKey};
use orihon::{Archive, Entry, Key, PgArchive};
use protocol::commands::research::OrihonEntry;

/// An older conversation is history. Recall and the `orihon` tool still find it.
const FRESH_HOURS: i64 = 24;

fn fresh() -> DateTime<Utc> {
    Utc::now() - TimeDelta::hours(FRESH_HOURS)
}

/// Turns that `caller` has not seen, newest first. A paper boat already covers everything before it.
/// The caller of this function has checked the operator's binding to the room.
pub async fn postgres(
    pool: &sqlx::PgPool,
    room: &RoomKey,
    operator: &OperatorKey,
    caller: Option<&HarnessSession>,
) -> Result<Vec<Entry>> {
    if recording::mode_pg(pool, room).await? == OrihonMode::Off {
        return Ok(Vec::new());
    }
    let boat = origami::Room { pool, key: room }
        .boated_at(operator)
        .await?;

    unheard(
        &PgArchive::new(pool, room),
        caller,
        fresh().max(boat.unwrap_or_default()),
    )
    .await
}

/// Vault rooms have no paper boats.
pub async fn vault(
    archive: &impl Archive,
    mode: OrihonMode,
    caller: &HarnessSession,
) -> Result<Vec<Entry>> {
    if mode == OrihonMode::Off {
        return Ok(Vec::new());
    }
    unheard(archive, Some(caller), fresh()).await
}

/// The entry as every Orihon reply shows it.
pub fn wire(entry: Entry) -> Result<OrihonEntry> {
    let Key::Node(span) = entry.key() else {
        let text = entry.text().to_owned();
        return unit(&entry, text);
    };

    Ok(OrihonEntry::Fold {
        level: span.level(),
        first: span.first(),
        last: span.last(),
        text: entry.into_text(),
    })
}

fn unit(entry: &Entry, text: String) -> Result<OrihonEntry> {
    Ok(OrihonEntry::Unit {
        seq: entry.key().first(),
        text,
        origin: entry.origin().cloned(),
        recorded_at: entry
            .recorded_at()
            .map(Rfc3339Timestamp::from_utc)
            .transpose()?,
    })
}
