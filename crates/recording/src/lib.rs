//! Orihon recording settings. Mode history never occupies conversation coordinates.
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

/// Capture the recording boundary before taking the write connection, even on a single-slot pool.
pub async fn postgres(
    pool: &sqlx::PgPool,
    room: &RoomKey,
    operator: &hearth_ids::OperatorKey,
    mode: Mode,
) -> Result<Transition, Error> {
    let next = PgArchive::new(pool, room).next_seq().await?;
    let start = i64::try_from(next).map_err(|_| Error::InvalidState)?;
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT 1 FROM spirits WHERE room=$1 AND operator_key=$2 AND status=$3 FOR SHARE")
        .bind(room.as_str())
        .bind(operator.as_str())
        .bind(hearth::machines::spirits::SpiritLifecycle::Active.as_str())
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO room_settings(room,key,value_json)
                  VALUES($1,'orihon_mode',jsonb_build_object('mode',$2::text))
                  ON CONFLICT (room,key) DO NOTHING",
    )
    .bind(room.as_str())
    .bind(Mode::Off.as_str())
    .execute(&mut *tx)
    .await?;
    let current: String = sqlx::query_scalar(
        "SELECT value_json->>'mode' FROM room_settings
                                          WHERE room=$1 AND key='orihon_mode' FOR UPDATE",
    )
    .bind(room.as_str())
    .fetch_one(&mut *tx)
    .await?;
    let edge = change(room, &current, mode)?;

    sqlx::query(
        "UPDATE room_settings SET updated_at=clock_timestamp(),
                value_json=jsonb_build_object('mode',$2::text,'start_seq',$3::bigint)
                WHERE room=$1 AND key='orihon_mode'",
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

    /// Serialize local callers and refuse contention from another open process.
    pub async fn set(&self, mode: Mode) -> Result<Transition, Error> {
        let _guard = self.gate.lock().await;
        let lock_path = self.directory.join("settings.lock");
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(lock_path)?;
        lock.try_lock().map_err(std::io::Error::from)?;

        let next = self.archive.next_seq().await?;
        let edge = if next == 0 {
            change(&self.room, Mode::Off.as_str(), mode)?
        } else {
            let previous = self.archive.load(Key::Unit(next - 1)).await?;
            change(&self.room, previous.text(), mode)?
        };
        let entry = Entry::new(Key::Unit(next), mode.as_str())?;
        self.archive.save(&entry).await?;

        Ok(edge)
    }
}
