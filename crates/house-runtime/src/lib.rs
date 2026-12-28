//! One Host owns a House. Room handles are valid only until their cancellation signal.

mod background;
mod proof;
mod spirits;

use akasha::EmbedClient;
use anyhow::{Result, bail};
use dispatch::{HouseBackend, RoomIdentity, VaultHouse};
use hearth_ids::RoomKey;
use jev_client::JevClient;
use proof_receipts::Store;
use protocol::HouseMode;
use sessions::Sessions;
use sqlx::PgPool;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::{Notify, RwLock};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

pub struct Config {
    pub state_dir: PathBuf,
    pub secret: [u8; 32],
    pub mode: Mode,
}

pub enum Mode {
    Vault {
        root: PathBuf,
        rooms: Vec<RoomKey>,
    },
    Postgres {
        database_url: String,
        nats_url: String,
        source: RoomSource,
        /// Shared by every room. Without it, recall is lexical only.
        embed_client: Option<Arc<EmbedClient>>,
        /// Optional TypeSafe/Jev judge shared across GIGA and turn seams.
        jev_client: Option<Arc<JevClient>>,
    },
}

pub enum RoomSource {
    /// An allowlist, not authority to reopen retired rooms.
    Configured(Vec<RoomKey>),
    Spirits,
}

pub struct House {
    runtime: Arc<Runtime>,
    pool: Option<PgPool>,
    proofs: Store,
}

struct Runtime {
    state_dir: PathBuf,
    routes: RwLock<BTreeMap<RoomKey, Arc<Room>>>,
    cancel: CancellationToken,
    room_root: CancellationToken,
    tasks: TaskTracker,
    reconcile: Arc<Notify>,
}

pub struct Room {
    pub backend: HouseBackend,
    pub sessions: Sessions,
    pub cancel: CancellationToken,
    /// Register before checking cancellation, including before handing off an upgrade.
    pub tasks: TaskTracker,
}

impl House {
    pub async fn start(config: Config) -> Result<Arc<Self>> {
        tokio::fs::create_dir_all(&config.state_dir).await?;
        let runtime = Arc::new(Runtime {
            state_dir: tokio::fs::canonicalize(config.state_dir).await?,
            routes: RwLock::default(),
            cancel: CancellationToken::new(),
            room_root: CancellationToken::new(),
            tasks: TaskTracker::new(),
            reconcile: Arc::default(),
        });
        let (pool, proofs, result) = match config.mode {
            Mode::Vault { root, rooms } => {
                let result = runtime.open_vault(&root, rooms).await;
                (None, Store::vault(root), result)
            }
            Mode::Postgres {
                database_url,
                nats_url,
                source,
                embed_client,
                jev_client,
            } => {
                let pool = PgPool::connect(&database_url).await?;
                let result = spirits::start(
                    runtime.clone(),
                    pool.clone(),
                    &nats_url,
                    config.secret,
                    source,
                    embed_client,
                    jev_client,
                )
                .await;
                (Some(pool.clone()), Store::postgres(pool), result)
            }
        };
        let house = Self {
            runtime,
            pool,
            proofs,
        };

        if let Err(error) = result {
            house.shutdown().await;
            return Err(error);
        }

        Ok(Arc::new(house))
    }

    pub fn mode(&self) -> HouseMode {
        match self.pool {
            Some(_) => HouseMode::Postgres,
            None => HouseMode::Vault,
        }
    }

    pub async fn rooms(&self) -> Vec<RoomKey> {
        self.runtime.routes.read().await.keys().cloned().collect()
    }

    pub async fn room(&self, key: &RoomKey) -> Option<Arc<Room>> {
        self.runtime.routes.read().await.get(key).cloned()
    }

    /// Fence new requests, join all generations (including retired rooms), then close SQL.
    pub async fn shutdown(&self) {
        let mut routes = self.runtime.routes.write().await;
        self.runtime.stop();
        routes.clear();
        drop(routes);

        self.runtime.tasks.close();
        self.runtime.tasks.wait().await;

        if let Some(pool) = &self.pool {
            pool.close().await;
        }
    }
}

impl Drop for House {
    fn drop(&mut self) {
        self.runtime.stop();
    }
}

impl Runtime {
    fn stop(&self) {
        // A room-only cancellation retires the consumer. House shutdown preserves it.
        self.cancel.cancel();
        self.room_root.cancel();
    }

    async fn open_vault(&self, root: &Path, rooms: Vec<RoomKey>) -> Result<()> {
        if rooms.is_empty() {
            bail!("Vault requires a configured room");
        }

        for room in rooms {
            if self.routes.read().await.contains_key(&room) {
                bail!("duplicate Vault room {room}");
            }

            let identity = RoomIdentity {
                room,
                operator: None,
            };
            let backend = HouseBackend::Vault(VaultHouse::open(root, identity)?);
            self.publish(self.prepare(backend).await?).await;
        }

        Ok(())
    }

    async fn prepare(&self, backend: HouseBackend) -> Result<Room> {
        let root = self.state_dir.clone();
        let key = backend.identity().room.clone();
        let sessions = tokio::task::spawn_blocking(move || Sessions::open(&root, &key)).await??;

        Ok(Room {
            backend,
            sessions,
            cancel: self.room_root.child_token(),
            tasks: TaskTracker::new(),
        })
    }

    async fn publish(&self, room: Room) {
        let room = Arc::new(room);
        let mut routes = self.routes.write().await;

        // Shutdown can race an in-flight open. Still join its workers, but never route it.
        if !self.cancel.is_cancelled() {
            routes.insert(room.backend.identity().room.clone(), room.clone());
        }

        let reconcile = self.reconcile.clone();
        self.tasks.spawn(async move {
            room.cancel.cancelled().await;
            room.tasks.close();
            room.tasks.wait().await;
            reconcile.notify_one();
        });
    }
}
