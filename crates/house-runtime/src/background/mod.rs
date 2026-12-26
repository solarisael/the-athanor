//! PostgreSQL rooms own both workers; the House drains their shared connection last.
mod extraction;

use std::{sync::Arc, time::Duration};

use anyhow::{Result, anyhow};
use async_nats::{Client, jetstream};
use chrono::Utc;
use dispatch::RoomIdentity;
use giga::{RoomWorker, RunOutcome, Store};
use hearth::machines::{Transition, giga::GigaWorkerEvent};
use hearth_ids::{RoomKey, Slug};
use insula::Insula;
use jev_client::JevClient;
use origami::cranes::Broker;
use sqlx::PgPool;
use tokio::{
    sync::oneshot,
    time::{MissedTickBehavior, interval, timeout},
};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use extraction::{Judge, Local};

const IO_LIMIT: Duration = Duration::from_secs(5);

// async-nats takes credentials from ConnectOptions, not the server address.
// Keep them out of the address used for reconnects and diagnostic messages.
async fn connect(endpoint: &str) -> Result<Client> {
    let mut url = url::Url::parse(endpoint)?;
    let decode = |part: &str| {
        percent_encoding::percent_decode_str(part)
            .decode_utf8()
            .map(|s| s.into_owned())
    };
    let options = match (url.username(), url.password()) {
        ("", None) => async_nats::ConnectOptions::new(),
        (token, None) => async_nats::ConnectOptions::with_token(decode(token)?),
        (user, Some(password)) => {
            async_nats::ConnectOptions::with_user_and_password(decode(user)?, decode(password)?)
        }
    };
    url.set_password(None)
        .map_err(|_| anyhow!("invalid broker URL"))?;
    url.set_username("")
        .map_err(|_| anyhow!("invalid broker URL"))?;

    Ok(options.connect(url.as_str()).await?)
}

#[derive(Clone)]
pub(crate) struct Background {
    pool: PgPool,
    client: Client,
    secret: [u8; 32],
    insula: Insula,
    jev_client: Option<Arc<JevClient>>,
    shutdown: CancellationToken,
    consumers: TaskTracker,
}

impl Background {
    pub(crate) async fn start(
        pool: PgPool,
        nats_url: &str,
        house_id: Slug,
        secret: [u8; 32],
        cancel: CancellationToken,
        tasks: &TaskTracker,
        jev_client: Option<Arc<JevClient>>,
    ) -> Result<Self> {
        let client = timeout(IO_LIMIT, connect(nats_url))
            .await?
            .map_err(|_| anyhow!("House NATS connection failed"))?;
        let background = Self {
            insula: Insula::new(pool.clone(), house_id),
            jev_client,
            pool,
            client: client.clone(),
            secret,
            shutdown: cancel.clone(),
            consumers: TaskTracker::new(),
        };
        let consumers = background.consumers.clone();
        tasks.spawn(async move {
            cancel.cancelled().await;
            consumers.close();
            consumers.wait().await;

            if !matches!(timeout(IO_LIMIT, client.drain()).await, Ok(Ok(()))) {
                eprintln!("House NATS drain failed");
            }
        });

        Ok(background)
    }

    // The broker borrows its room and signing key. Open it inside the owning task,
    // but do not publish a room until JetStream has accepted its durable route.
    pub(crate) async fn open(&self, room: &crate::Room) -> Result<()> {
        let (ready, opened) = oneshot::channel();
        let background = self.clone();
        let identity = room.backend.identity().clone();
        let cancel = room.cancel.clone();
        let consumer = self.consumers.token();
        room.tasks.spawn(async move {
            let _consumer = consumer;
            background.serve(&identity, &cancel, ready).await;
        });

        opened
            .await
            .map_err(|_| anyhow!("Room worker startup interrupted"))?
    }

    async fn serve(
        &self,
        identity: &RoomIdentity,
        cancel: &CancellationToken,
        ready: oneshot::Sender<Result<()>>,
    ) {
        let key = &identity.room;
        let room = origami::Room {
            pool: &self.pool,
            key,
        };
        let open = Broker::open(self.client.clone(), room, &self.secret);

        let Ok(Ok(broker)) = timeout(IO_LIMIT, open).await else {
            let _ = ready.send(Err(anyhow!("JetStream rejected the room consumer")));
            return;
        };

        if ready.send(Ok(())).is_ok() {
            tokio::join!(
                self.cranes(key, &broker, cancel),
                self.giga(identity, cancel)
            );
        }

        // A process restart must preserve the cursor. Retirement ends ownership.
        if !self.shutdown.is_cancelled() {
            let js = jetstream::new(self.client.clone());
            let name = format!("boat-{}", key.as_str());
            let remove = js.delete_consumer_from_stream(&name, "ATHANOR_BOAT_READY_V1");

            if !matches!(timeout(IO_LIMIT, remove).await, Ok(Ok(_))) {
                eprintln!("Cannot remove retired JetStream consumer {name}");
            }
        }
    }

    async fn cranes(&self, key: &RoomKey, broker: &Broker<'_>, cancel: &CancellationToken) {
        let mut changes = Vec::new();
        let mut ticks = interval(Duration::from_millis(250));
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);

        while cancel.run_until_cancelled(ticks.tick()).await.is_some() {
            let (sent, received) = tokio::join!(
                timeout(IO_LIMIT, broker.relay(&mut changes)),
                timeout(IO_LIMIT, broker.receive()),
            );
            // An unsuccessful publication can still commit lease and retry edges.
            self.record(&changes).await;
            changes.clear();

            if !matches!(sent, Ok(Ok(_))) {
                eprintln!("Crane relay failed for {}", key.as_str());
            }
            if !matches!(received, Ok(Ok(_))) {
                eprintln!("Crane receive failed for {}", key.as_str());
            }
        }
    }

    async fn giga(&self, identity: &RoomIdentity, cancel: &CancellationToken) {
        let deadline = jev_client::worker_deadline(self.jev_client.as_deref(), IO_LIMIT);
        let mut worker = RoomWorker::new(identity.room.clone(), deadline);
        let store = Store::new(self.pool.clone());
        let local = Local {
            pool: &self.pool,
            operator: identity.operator.as_ref(),
        };
        let classifier = Judge {
            jev: self.jev_client.as_deref(),
            room: &identity.room,
            local: &local,
        };
        let mut ticks = interval(Duration::from_secs(1));
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        self.worker_edge(&mut worker, GigaWorkerEvent::Enable).await;

        // Let an admitted capture settle. RoomWorker bounds the claim and commit
        // independently, and an interrupted lease is reclaimed by PostgreSQL.
        while cancel.run_until_cancelled(ticks.tick()).await.is_some() {
            let changes = match worker.run_once(&store, &local, &classifier).await {
                Ok(RunOutcome::NoClaim(changes)) => changes,
                Ok(RunOutcome::Settled {
                    transitions,
                    failure,
                    event_id,
                    ..
                }) => {
                    if let Some(failure) = failure {
                        eprintln!("GIGA event {event_id} classification failed: {failure:?}");
                    }
                    transitions
                }
                Err(error) => {
                    eprintln!("GIGA worker error for {}: {error}", identity.room.as_str());
                    continue;
                }
            };
            self.record(&changes).await;
        }

        self.worker_edge(&mut worker, GigaWorkerEvent::BeginClose)
            .await;
        self.worker_edge(&mut worker, GigaWorkerEvent::Closed).await;
    }

    async fn worker_edge(&self, worker: &mut RoomWorker, event: GigaWorkerEvent) {
        match worker.transition(event) {
            Ok(edge) => self.record(&[edge]).await,
            Err(error) => eprintln!("GIGA worker step failed: {error}"),
        }
    }

    async fn record(&self, changes: &[Transition]) {
        for change in changes {
            let write = self.insula.record_transition(change, Utc::now());

            if !matches!(timeout(IO_LIMIT, write).await, Ok(Ok(()))) {
                eprintln!("Insula missed {}:{}", change.machine, change.event);
            }
        }
    }
}

#[cfg(test)]
mod tests;
