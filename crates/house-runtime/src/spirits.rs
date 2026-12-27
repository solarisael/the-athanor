//! NOTIFY is an invalidation only. PostgreSQL decides ownership on every reconciliation.

use crate::{RoomSource, Runtime, background::Background};
use akasha::{EmbedClient, spirits::active_spirits};
use anyhow::{Context, Result, bail};
use dispatch::{Embeddings, HouseBackend, PgHouse, RoomIdentity};
use hearth_ids::{OperatorKey, RoomKey, Slug};
use jev_client::JevClient;
use sqlx::{PgPool, postgres::PgListener};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio_util::task::TaskTracker;

struct Supervisor {
    runtime: Arc<Runtime>,
    pool: PgPool,
    source: RoomSource,
    house_id: Slug,
    secret: [u8; 32],
    embeddings: Option<Embeddings>,
    jev_client: Option<Arc<JevClient>>,
    background: Background,
    draining: BTreeMap<RoomKey, TaskTracker>,
}

pub(super) async fn start(
    runtime: Arc<Runtime>,
    pool: PgPool,
    nats_url: &str,
    secret: [u8; 32],
    source: RoomSource,
    embed_client: Option<Arc<EmbedClient>>,
    jev_client: Option<Arc<JevClient>>,
) -> Result<()> {
    let house_id = dispatch::postgres_house_id(&runtime.state_dir)?;
    // Listen before taking the first snapshot: a commit during startup cannot be missed.
    let listener = listen(&pool).await?;
    let background = Background::start(
        pool.clone(),
        nats_url,
        house_id.clone(),
        secret,
        runtime.cancel.clone(),
        &runtime.tasks,
        jev_client.clone(),
    )
    .await?;
    let mut supervisor = Supervisor {
        runtime: runtime.clone(),
        embeddings: embed_client
            .map(|client| Embeddings::new(&pool, client, runtime.tasks.clone())),
        pool,
        source,
        house_id,
        secret,
        jev_client,
        background,
        draining: BTreeMap::new(),
    };
    let active = supervisor.active().await?;

    if let RoomSource::Configured(keys) = &supervisor.source
        && (active.is_empty() || active.len() != keys.len())
    {
        bail!("configured rooms must be distinct active spirits");
    }

    supervisor.reconcile(active).await?;

    // A reconnect must not delay a replacement made ready by a finished drain.
    let watcher = runtime.clone();
    let pool = supervisor.pool.clone();
    runtime.tasks.spawn(async move {
        watcher
            .cancel
            .run_until_cancelled(watch(&watcher, &pool, listener))
            .await;
    });
    runtime.tasks.spawn(supervisor.follow());
    Ok(())
}

async fn listen(pool: &PgPool) -> Result<PgListener> {
    let mut listener = PgListener::connect_with(pool).await?;
    listener.listen("athanor_spirits").await?;

    Ok(listener)
}

async fn watch(runtime: &Runtime, pool: &PgPool, mut listener: PgListener) {
    loop {
        // Ok(None) means SQLx reconnected over a gap. Either way, reload the full set.
        while listener.try_recv().await.is_ok() {
            while listener.next_buffered().is_some() {}
            runtime.reconcile.notify_one();
        }

        drop(listener);
        eprintln!("House lost LISTEN athanor_spirits; reconnecting");
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;

            match listen(pool).await {
                Ok(connected) => {
                    listener = connected;
                    break;
                }
                Err(_) => eprintln!("House still cannot LISTEN for spirit changes"),
            }
        }

        runtime.reconcile.notify_one();
    }
}

impl Supervisor {
    async fn follow(mut self) {
        let cancel = self.runtime.cancel.clone();

        loop {
            let next = async {
                self.runtime.reconcile.notified().await;
                self.active().await
            };
            let Some(active) = cancel.run_until_cancelled(next).await else {
                return;
            };

            let result = match active {
                Ok(wanted) => self.reconcile(wanted).await,
                Err(error) => Err(error),
            };

            if let Err(error) = result {
                eprintln!("House could not reconcile spirits: {error}");
                tokio::select! {
                    _ = cancel.cancelled() => return,
                    _ = tokio::time::sleep(Duration::from_secs(1)) => self.runtime.reconcile.notify_one(),
                }
            }
        }
    }

    async fn reconcile(&mut self, mut wanted: BTreeMap<RoomKey, OperatorKey>) -> Result<()> {
        self.retire_stale(&mut wanted).await;
        let mut result = Ok(());

        for (room, operator) in wanted {
            if self.runtime.cancel.is_cancelled() {
                break;
            }
            if self.draining.contains_key(&room) {
                continue;
            }

            let identity = RoomIdentity {
                room: room.clone(),
                operator: Some(operator),
            };
            // A corrupt ledger must not prevent other rooms from opening.
            if let Err(error) = self.open(identity).await {
                result = Err(error).with_context(|| format!("cannot open room {room}"));
            }
        }

        result
    }

    async fn active(&self) -> Result<BTreeMap<RoomKey, OperatorKey>> {
        let mut wanted = BTreeMap::new();

        for spirit in active_spirits(&self.pool).await? {
            let (Ok(room), Ok(operator)) = (
                RoomKey::parse(spirit.room),
                OperatorKey::parse(spirit.operator_key),
            ) else {
                eprintln!("House refused a spirit with an invalid room or operator key");
                continue;
            };

            if let RoomSource::Configured(keys) = &self.source
                && !keys.contains(&room)
            {
                continue;
            }

            wanted.insert(room, operator);
        }

        Ok(wanted)
    }

    async fn retire_stale(&mut self, wanted: &mut BTreeMap<RoomKey, OperatorKey>) {
        self.draining.retain(|_, tasks| !tasks.is_empty());
        let mut routes = self.runtime.routes.write().await;
        routes.retain(|key, room| {
            if wanted.get(key) == room.backend.identity().operator.as_ref() {
                wanted.remove(key);
                return true;
            }

            room.cancel.cancel();
            self.draining.insert(key.clone(), room.tasks.clone());
            false
        });
    }

    async fn open(&self, identity: RoomIdentity) -> Result<()> {
        let mut pg = PgHouse::new(
            self.pool.clone(),
            identity,
            self.house_id.clone(),
            self.secret,
        );
        if let Some(embeddings) = &self.embeddings {
            pg = pg.with_embeddings(embeddings.clone());
        }
        pg = pg.with_jev_client(self.jev_client.clone());
        pg.provision().await?;
        let room = self.runtime.prepare(HouseBackend::Postgres(pg)).await?;
        self.background.open(&room).await?;
        self.runtime.publish(room).await;

        Ok(())
    }
}
