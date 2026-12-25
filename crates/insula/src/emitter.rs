use chrono::{DateTime, Utc};
use hearth::machines::Transition;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::{RwLock, mpsc};
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::{IngestError, Insula, Observation, ObservationScope, transitions::valid_transition};

const MAX_PENDING: usize = 512;
const FLUSH_CEILING: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub enum Telemetry {
    /// A fresh move. Use TransitionOnce for redeliverable events.
    Transition(Transition, DateTime<Utc>),
    TransitionOnce(Uuid, Transition, DateTime<Utc>),
    Observation(ObservationScope, Observation),
}

#[derive(Debug)]
pub enum EmitError {
    Full(Telemetry),
    Closed(Telemetry),
    InvalidTransition(Telemetry),
}

#[derive(Debug)]
pub enum DrainError {
    Deadline,
    Task(tokio::task::JoinError),
    Transition(sqlx::Error),
    Observation(IngestError),
}

#[derive(Debug, Default)]
pub struct DrainReport {
    /// Confirmed writes and exact replays, not a count of new rows.
    pub processed: u64,
    /// Admitted items without confirmation, including any interrupted commit.
    pub unaccounted: u64,
}

#[derive(Default)]
struct Counts {
    admitted: AtomicU64,
    processed: AtomicU64,
}

#[derive(Clone)]
pub struct Emitter {
    // Enqueue holds a read permit only through try_send and accounting. Taking
    // the sole sender closes all clones without waiting on the database.
    sender: Arc<RwLock<Option<mpsc::Sender<Telemetry>>>>,
    counts: Arc<Counts>,
}

/// Dropping without shutdown cancels the task and may lose buffered telemetry.
#[must_use]
pub struct Writer {
    emitter: Emitter,
    task: JoinHandle<Result<(), DrainError>>,
}

impl Insula {
    /// Start a House-bound writer with at most 512 pending items plus one in flight.
    pub fn spawn_writer(self, capacity: NonZeroUsize) -> (Emitter, Writer) {
        let (tx, rx) = mpsc::channel(capacity.get().min(MAX_PENDING));
        let emitter = Emitter {
            sender: Arc::new(RwLock::new(Some(tx))),
            counts: Arc::default(),
        };
        let task = tokio::spawn(drain(self, rx, emitter.counts.clone()));

        (emitter.clone(), Writer { emitter, task })
    }
}

impl Emitter {
    /// Nonblocking. Refusals return the original item and never enter the drain counts.
    pub fn try_emit(&self, mut item: Telemetry) -> Result<(), Box<EmitError>> {
        if let Telemetry::Transition(edge, _) | Telemetry::TransitionOnce(_, edge, _) = &mut item {
            if !valid_transition(edge) {
                return Err(Box::new(EmitError::InvalidTransition(item)));
            }

            // A short ID can still own a caller's arbitrarily large scratch allocation.
            edge.subject_id.shrink_to_fit();
        } else if let Telemetry::Observation(scope, event) = &mut item {
            // RoomKey and Slug validate length but preserve the source String's capacity.
            // Their private buffers can't be shrunk in place.
            scope.room = scope.room.clone();
            event.operation = event.operation.clone();
        }

        let Ok(guard) = self.sender.try_read() else {
            return Err(Box::new(EmitError::Closed(item)));
        };
        let Some(tx) = guard.as_ref() else {
            return Err(Box::new(EmitError::Closed(item)));
        };

        match tx.try_send(item) {
            Ok(()) => {
                self.counts.admitted.fetch_add(1, Ordering::Relaxed);
                Ok(())
            }
            Err(mpsc::error::TrySendError::Full(item)) => Err(Box::new(EmitError::Full(item))),
            Err(mpsc::error::TrySendError::Closed(item)) => Err(Box::new(EmitError::Closed(item))),
        }
    }

    /// Final after shutdown, including on error. During admission this is a live estimate.
    pub fn report(&self) -> DrainReport {
        let processed = self.counts.processed.load(Ordering::Relaxed);
        let admitted = self.counts.admitted.load(Ordering::Relaxed);

        DrainReport {
            processed,
            unaccounted: admitted.saturating_sub(processed),
        }
    }
}

impl Writer {
    /// Stop admission, drain for at most five seconds, and join even after cancellation.
    /// On error read Emitter::report for the final unconfirmed count. No retries.
    pub async fn shutdown(mut self, within: Duration) -> Result<DrainReport, DrainError> {
        self.emitter.sender.write().await.take();
        let result = tokio::time::timeout(within.min(FLUSH_CEILING), &mut self.task).await;

        match result {
            Ok(result) => result.map_err(DrainError::Task)??,
            Err(_) => {
                self.task.abort();
                match (&mut self.task).await {
                    Ok(result) => result?,
                    Err(error) if error.is_cancelled() => return Err(DrainError::Deadline),
                    Err(error) => return Err(DrainError::Task(error)),
                }
            }
        }

        Ok(self.emitter.report())
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        if let Ok(mut sender) = self.emitter.sender.try_write() {
            sender.take();
        }
        self.task.abort();
    }
}

async fn drain(
    store: Insula,
    mut rx: mpsc::Receiver<Telemetry>,
    counts: Arc<Counts>,
) -> Result<(), DrainError> {
    let mut first_error = None;

    // One refused row must not discard unrelated later moves.
    while let Some(item) = rx.recv().await {
        match persist(&store, item).await {
            Ok(()) => {
                counts.processed.fetch_add(1, Ordering::Relaxed);
            }
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }

    first_error.map_or(Ok(()), Err)
}

async fn persist(store: &Insula, item: Telemetry) -> Result<(), DrainError> {
    match item {
        Telemetry::Transition(transition, observed_at) => store
            .record_transition(&transition, observed_at)
            .await
            .map_err(DrainError::Transition),
        Telemetry::TransitionOnce(id, transition, observed_at) => store
            .record_transition_once(id, &transition, observed_at)
            .await
            .map(|_| ())
            .map_err(DrainError::Transition),
        Telemetry::Observation(scope, event) => store
            .ingest(&scope, &[event])
            .await
            .map(|_| ())
            .map_err(DrainError::Observation),
    }
}
