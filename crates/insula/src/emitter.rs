use chrono::{DateTime, Utc};
use hearth::machines::Transition;
use std::{num::NonZeroUsize, time::Duration};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::{Insula, Observation, ObservationScope, observations::IngestError};

#[derive(Debug)]
pub enum Telemetry {
    Transition(Transition, DateTime<Utc>),
    Observation(ObservationScope, Observation),
}

#[derive(Clone)]
pub struct Emitter(mpsc::Sender<Telemetry>);

#[derive(Debug)]
pub enum DrainError {
    Deadline,
    Task(tokio::task::JoinError),
    Transition(sqlx::Error),
    Observation(IngestError),
}

#[derive(Debug, Default)]
pub struct DrainReport {
    pub processed: u64,
}

/// Owns the drain task. Dropping without shutdown cancels and may lose buffered telemetry.
#[must_use]
pub struct Writer {
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<Result<DrainReport, DrainError>>,
}

impl Insula {
    /// Start one House-bound writer on the current Tokio runtime.
    pub fn spawn_writer(self, capacity: NonZeroUsize) -> (Emitter, Writer) {
        let (tx, rx) = mpsc::channel(capacity.get().min(tokio::sync::Semaphore::MAX_PERMITS));
        let (stop, stopping) = oneshot::channel();
        let task = tokio::spawn(drain(self, rx, stopping));

        (
            Emitter(tx),
            Writer {
                stop: Some(stop),
                task,
            },
        )
    }
}

impl Emitter {
    /// Enqueue without waiting. Full or closed returns the unsent item to its caller.
    pub fn try_emit(
        &self,
        item: Telemetry,
    ) -> Result<(), Box<mpsc::error::TrySendError<Telemetry>>> {
        self.0.try_send(item).map_err(Box::new)
    }
}

impl Writer {
    /// Close admission, persist the remaining queue, and await the writer.
    /// Deadline or SQL failure leaves delivery unconfirmed; there are no silent retries.
    pub async fn shutdown(mut self, within: Duration) -> Result<DrainReport, DrainError> {
        drop(self.stop.take());

        match tokio::time::timeout(within, &mut self.task).await {
            Ok(result) => result.map_err(DrainError::Task)?,
            Err(_) => {
                self.task.abort();
                match (&mut self.task).await {
                    Ok(result) => result,
                    Err(error) if error.is_cancelled() => Err(DrainError::Deadline),
                    Err(error) => Err(DrainError::Task(error)),
                }
            }
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn drain(
    store: Insula,
    mut rx: mpsc::Receiver<Telemetry>,
    mut stopping: oneshot::Receiver<()>,
) -> Result<DrainReport, DrainError> {
    let mut report = DrainReport::default();

    loop {
        tokio::select! {
            biased;
            _ = &mut stopping => {
                rx.close();
                break;
            }
            item = rx.recv() => {
                let Some(item) = item else { return Ok(report) };
                persist(&store, item).await?;
                report.processed += 1;
            }
        }
    }

    while let Some(item) = rx.recv().await {
        persist(&store, item).await?;
        report.processed += 1;
    }

    Ok(report)
}

async fn persist(store: &Insula, item: Telemetry) -> Result<(), DrainError> {
    match item {
        Telemetry::Transition(transition, observed_at) => store
            .record_transition(&transition, observed_at)
            .await
            .map_err(DrainError::Transition),
        Telemetry::Observation(scope, event) => store
            .ingest(&scope, &[event])
            .await
            .map(|_| ())
            .map_err(DrainError::Observation),
    }
}
