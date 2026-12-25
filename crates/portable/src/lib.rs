//! Room-local leases and durable inboxes for portable sessions.
//! A successful control queues work; it does not attest to execution by the adapter.

mod ledger;
mod store;

use hearth_ids::RoomKey;
use ledger::{Change, Ledger};
use protocol::{Failure, FailureClass, PortableReply, PortableRequest, commands::runtime::ChatSay};
use std::{path::Path, sync::Arc};
use store::Store;
use tokio::{sync::Mutex, time::Instant};

/// Clones share admission to one room's filesystem transactions.
#[derive(Clone)]
pub struct Registry(Arc<Mutex<Store>>);

impl Registry {
    /// Synchronously recover the room. A corrupt ledger is not a fresh room.
    pub fn open(root: &Path, room: &RoomKey) -> Result<Self, Failure> {
        let store = Store::open(root, room)?;

        Ok(Self(Arc::new(Mutex::new(store))))
    }

    /// ChatDelivery consumes one exact instance's inbox before returning it (at most once).
    pub async fn apply(&self, request: PortableRequest) -> Result<PortableReply, Failure> {
        self.transact(None, move |ledger| ledger.apply(request))
            .await
    }

    /// Enqueue only for a live, explicitly attached recipient. Never broadcast or reroute.
    pub async fn deliver(&self, cmd: &ChatSay) -> Result<(), Failure> {
        let message = cmd.clone();

        self.transact(None, move |ledger| ledger.deliver(message))
            .await
    }

    /// Bound admission, not the commit. Callers must await an admitted write.
    pub async fn deliver_until(&self, cmd: &ChatSay, deadline: Instant) -> Result<(), Failure> {
        let message = cmd.clone();

        self.transact(Some(deadline), move |ledger| ledger.deliver(message))
            .await
    }

    async fn transact<T: Send + 'static>(
        &self,
        deadline: Option<Instant>,
        operation: impl FnOnce(&mut Ledger) -> Result<Change<T>, Failure> + Send + 'static,
    ) -> Result<T, Failure> {
        // Acquire before spawning: a busy room uses one blocking thread, not one per waiter.
        let lock = self.0.clone().lock_owned();
        let store = match deadline {
            Some(end) => tokio::time::timeout_at(end, lock)
                .await
                .map_err(|_| timeout())?,
            None => lock.await,
        };

        tokio::task::spawn_blocking(move || {
            store.transact(|ledger| {
                if deadline.is_some_and(|end| Instant::now() >= end) {
                    return Err(timeout());
                }

                operation(ledger)
            })
        })
        .await
        .map_err(|_| uncertain())?
    }
}

fn timeout() -> Failure {
    Failure::new(
        FailureClass::Timeout,
        "chat_deadline",
        "portable",
        "Chat delivery deadline passed",
    )
}

fn uncertain() -> Failure {
    Failure::new(
        FailureClass::OutcomeUnknown,
        "session_commit_unknown",
        "portable",
        "Could not confirm the session ledger commit",
    )
}
