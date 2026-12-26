//! Orihon recording settings. Mode history never occupies conversation coordinates.
use chrono::{DateTime, Utc};
use hearth::{
    StateAtom, Transition,
    machines::orihon::{OrihonMode as Mode, OrihonModeEvent as Event, step_mode},
};
use hearth_ids::RoomKey;
use orihon::{Archive, Entry, FileArchive, Key, PgArchive};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Illegal recording mode transition")]
    IllegalTransition,
    #[error("Recording settings are invalid")]
    InvalidState,
    #[error("Recording database failed")]
    Database(#[from] sqlx::Error),
    #[error("Recording archive failed")]
    Archive(#[from] anyhow::Error),
    #[error("Recording files unavailable")]
    Io(#[from] std::io::Error),
}

fn change(room: &RoomKey, current: &str, mode: Mode) -> Result<Transition, Error> {
    let from = Mode::parse(current).ok_or(Error::InvalidState)?;
    let event = match mode {
        Mode::Off => Event::SetOff,
        Mode::Log => Event::SetLog,
        Mode::Fold => Event::SetFold,
    };
    let (_, edge) = step_mode(room.as_str(), from, event).map_err(|_| Error::IllegalTransition)?;

    Ok(edge)
}

/// Serialize the read of the mode and next sequence with append and mode changes,
/// even before the first settings row exists. The caller owns the spirit fence.
async fn lock_book(db: &mut sqlx::PgConnection, room: &RoomKey) -> Result<(), Error> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('orihon:' || $1::text, 0))")
        .bind(room.as_str())
        .execute(db)
        .await?;
    Ok(())
}

const MODE: &str =
    "SELECT value_json->>'mode' FROM room_settings WHERE room=$1 AND key='orihon_mode'";

pub async fn current(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    room: &RoomKey,
) -> Result<Mode, Error> {
    lock_book(tx, room).await?;
    let stored: Option<String> = sqlx::query_scalar(MODE)
        .bind(room.as_str())
        .fetch_optional(&mut **tx)
        .await?;
    parse(stored)
}

fn parse(stored: Option<String>) -> Result<Mode, Error> {
    Mode::parse(stored.as_deref().unwrap_or(Mode::Off.as_str())).ok_or(Error::InvalidState)
}

/// When capture was last switched on, or nothing while it is off. A room switched on by an older
/// Host reports its last mode change instead.
pub async fn since(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    room: &RoomKey,
) -> Result<Option<DateTime<Utc>>, Error> {
    let stored: Option<Option<DateTime<Utc>>> = sqlx::query_scalar(
        "SELECT CASE WHEN value_json->>'mode' <> 'off'
             THEN coalesce((value_json->>'since')::timestamptz, updated_at) END
         FROM room_settings WHERE room=$1 AND key='orihon_mode'",
    )
    .bind(room.as_str())
    .fetch_optional(&mut **tx)
    .await?;

    Ok(stored.flatten())
}

/// The mode without the recording lock, for readers that never write the archive.
pub async fn mode_pg(pool: &sqlx::PgPool, room: &RoomKey) -> Result<Mode, Error> {
    let stored: Option<String> = sqlx::query_scalar(MODE)
        .bind(room.as_str())
        .fetch_optional(pool)
        .await?;
    parse(stored)
}

async fn backfill(mode: Mode, archive: &impl Archive) -> Result<(), Error> {
    if mode == Mode::Fold {
        orihon_fold::sync_folds(archive, &orihon_fold::ExtractiveCondenser).await?;
    }
    Ok(())
}

/// The fence uses its own pool: archive reads and writes still work on a single-slot store.
pub async fn postgres(
    pool: &sqlx::PgPool,
    mut tx: sqlx::Transaction<'_, sqlx::Postgres>,
    room: &RoomKey,
    mode: Mode,
) -> Result<Transition, Error> {
    let prior = current(&mut tx, room).await?;
    let edge = change(room, prior.as_str(), mode)?;
    let archive = PgArchive::new(pool, room);
    let start = i64::try_from(archive.next_seq().await?).map_err(|_| Error::InvalidState)?;
    backfill(mode, &archive).await?;

    sqlx::query(
        "INSERT INTO room_settings(room,key,value_json)
         VALUES($1,'orihon_mode',jsonb_build_object(
             'mode',$2::text,'start_seq',$3::bigint,'since',clock_timestamp()))
         ON CONFLICT (room,key) DO UPDATE SET updated_at=clock_timestamp(),
             value_json=excluded.value_json || CASE WHEN room_settings.value_json->>'mode'='off'
                 THEN '{}' ELSE jsonb_build_object('since', coalesce(
                     room_settings.value_json->'since', to_jsonb(room_settings.updated_at))) END",
    )
    .bind(room.as_str())
    .bind(mode.as_str())
    .bind(start)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    Ok(edge)
}

pub struct ModeLog {
    room: RoomKey,
    directory: PathBuf,
    archive: FileArchive,
    gate: tokio::sync::Mutex<()>,
}

/// Keep both locks alive through the archive operation, not just the mode read.
pub struct LockedMode<'a> {
    _gate: tokio::sync::MutexGuard<'a, ()>,
    _file: fs::File,
    next: u64,
    mode: Mode,
}

impl LockedMode<'_> {
    pub fn mode(&self) -> Mode {
        self.mode
    }
}

impl ModeLog {
    /// When capture was last switched on, from the time each mode change was stored.
    pub async fn since(&self, locked: &LockedMode<'_>) -> Result<Option<DateTime<Utc>>, Error> {
        let mut since = None;

        for seq in (0..locked.next).rev() {
            let change = self.archive.load(Key::Unit(seq)).await?;

            if change.text() == Mode::Off.as_str() {
                break;
            }
            since = change.recorded_at();
        }
        Ok(since)
    }
}

impl ModeLog {
    /// Keep the control log outside the indexed room tree, under a trusted root.
    pub fn open(root: &Path, room: &RoomKey) -> Result<Self, Error> {
        let control = root.join(".orihon-mode");
        fs::create_dir_all(&control)?;

        if !control.symlink_metadata()?.is_dir() {
            return Err(Error::InvalidState);
        }

        let directory = control.join(room.as_str());
        fs::create_dir_all(&directory)?;

        if !directory.symlink_metadata()?.is_dir() {
            return Err(Error::InvalidState);
        }

        Ok(Self {
            room: room.clone(),
            directory,
            archive: FileArchive::new(&control, room),
            gate: tokio::sync::Mutex::new(()),
        })
    }

    /// Queue local sessions before waiting for another Host, off the async executor.
    pub async fn lock(&self) -> Result<LockedMode<'_>, Error> {
        let gate = self.gate.lock().await;
        let lock_path = self.directory.join("settings.lock");
        let lock = tokio::task::spawn_blocking(move || {
            let file = fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(lock_path)?;
            file.lock()?;
            Ok::<_, std::io::Error>(file)
        })
        .await
        .map_err(std::io::Error::other)??;

        let next = self.archive.next_seq().await?;
        let mode = if next == 0 {
            Mode::Off
        } else {
            let previous = self.archive.load(Key::Unit(next - 1)).await?;
            Mode::parse(previous.text()).ok_or(Error::InvalidState)?
        };
        Ok(LockedMode {
            _gate: gate,
            _file: lock,
            next,
            mode,
        })
    }

    pub async fn set(&self, mode: Mode, book: &FileArchive) -> Result<Transition, Error> {
        let guard = self.lock().await?;
        let edge = change(&self.room, guard.mode.as_str(), mode)?;
        backfill(mode, book).await?;
        let entry = Entry::new(Key::Unit(guard.next), mode.as_str())?;
        self.archive.save(&entry).await?;

        Ok(edge)
    }
}

const RECALL_KEY: &str = "recall_mode";

pub async fn recall_mode_pg(pool: &sqlx::PgPool, room: &RoomKey) -> Result<String, Error> {
    let stored: Option<String> = sqlx::query_scalar(
        "SELECT value_json->>'mode' FROM room_settings WHERE room=$1 AND key=$2",
    )
    .bind(room.as_str())
    .bind(RECALL_KEY)
    .fetch_optional(pool)
    .await?;
    Ok(stored.unwrap_or_else(|| "auto".to_owned()))
}

impl ModeLog {
    pub async fn recall_mode(&self) -> Result<String, Error> {
        let _gate = self.gate.lock().await;
        let path = self.directory.join(RECALL_KEY);
        tokio::task::spawn_blocking(move || match fs::read_to_string(path) {
            Ok(text) => Ok(text.trim().to_owned()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok("auto".to_owned()),
            Err(error) => Err(error.into()),
        })
        .await
        .map_err(std::io::Error::other)?
    }

    pub async fn maybe_set_recall_mode(&self, mode: Option<&str>) -> Result<(), Error> {
        match mode {
            Some(value) => self.set_recall_mode(value).await,
            None => Ok(()),
        }
    }

    pub async fn set_recall_mode(&self, mode: &str) -> Result<(), Error> {
        let _gate = self.gate.lock().await;
        let path = self.directory.join(RECALL_KEY);
        let value = mode.to_owned();
        tokio::task::spawn_blocking(move || {
            let temp = path.with_extension("tmp");
            fs::write(&temp, value)?;
            fs::rename(temp, path)?;
            Ok::<_, Error>(())
        })
        .await
        .map_err(std::io::Error::other)?
    }
}
