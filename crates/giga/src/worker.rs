use std::{future::Future, time::Duration};

use hearth::machines::{
    Transition,
    giga::{GigaQueueState, GigaWorkerEvent, GigaWorkerState, step_worker},
};
use hearth_ids::{NonEmptyText, RoomKey};

use crate::{CandidateDraft, Error, Settlement, Source, Store, review::validate_drafts};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassifierFailure {
    Temporary,
    Rejected,
    Timeout,
    InvalidEvidence,
}

/// Comparison context is not citable evidence. Implementations may reuse an existing recall result.
pub trait RecallReader {
    fn known_memory(
        &self,
        room: &RoomKey,
        event_id: i64,
    ) -> impl Future<Output = Result<Vec<NonEmptyText<1024>>, ClassifierFailure>> + Send;
}

/// Host supplies the authenticated TypeSafe/Jev provider and owns its policy and credentials.
/// Both capabilities must be cancellation-safe and must not detach work from their futures.
pub trait Classifier {
    fn classify(
        &self,
        sources: &[Source],
        known_memory: &[NonEmptyText<1024>],
    ) -> impl Future<Output = Result<Vec<CandidateDraft>, ClassifierFailure>> + Send;
}

#[derive(Debug, PartialEq, Eq)]
pub enum RunOutcome {
    NoClaim(Vec<Transition>),
    Settled {
        event_id: i64,
        state: GigaQueueState,
        transitions: Vec<Transition>,
        failure: Option<ClassifierFailure>,
    },
}

/// Host owns scheduling. One mutable worker can process only one event at a time.
/// Dropping a run never detaches work; an unsettled durable lease is reclaimed on expiry.
pub struct RoomWorker {
    room: RoomKey,
    deadline: Duration,
    state: GigaWorkerState,
}

impl RoomWorker {
    pub fn new(room: RoomKey, deadline: Duration) -> Self {
        Self {
            room,
            deadline,
            state: GigaWorkerState::Idle,
        }
    }
    pub fn state(&self) -> GigaWorkerState {
        self.state
    }

    pub fn transition(&mut self, event: GigaWorkerEvent) -> Result<Transition, Error> {
        let (state, transition) = step_worker(self.room.as_str(), self.state, event)?;
        self.state = state;
        Ok(transition)
    }

    pub async fn run_once(
        &mut self,
        store: &Store,
        recall: &impl RecallReader,
        classifier: &impl Classifier,
    ) -> Result<RunOutcome, Error> {
        if self.state != GigaWorkerState::Running {
            return Err(Error::InvalidState);
        }

        let crate::Claim {
            lease,
            mut transitions,
        } = queue_io(store.claim(&self.room)).await?;
        let Some(lease) = lease else {
            return Ok(RunOutcome::NoClaim(transitions));
        };

        let event_id = lease.event_id();

        let result = tokio::time::timeout(self.deadline, async {
            let mut known = recall.known_memory(&self.room, event_id).await?;
            known.truncate(8);
            let drafts = classifier.classify(lease.sources(), &known).await?;
            validate_drafts(&drafts, lease.sources())
                .map_err(|_| ClassifierFailure::InvalidEvidence)?;
            Ok(drafts)
        })
        .await;
        let (settlement, failure) = disposition(result.unwrap_or(Err(ClassifierFailure::Timeout)));
        let (state, transition) = queue_io(store.settle(&self.room, lease, settlement)).await?;
        transitions.push(transition);
        Ok(RunOutcome::Settled {
            transitions,
            event_id,
            state,
            failure,
        })
    }
}

// A blocked database must not hold the worker through shutdown. A lost
// commit acknowledgement is a storage error, not permission to classify twice.
async fn queue_io<T>(operation: impl Future<Output = Result<T, Error>>) -> Result<T, Error> {
    tokio::time::timeout(Duration::from_secs(30), operation)
        .await
        .map_err(|_| sqlx::Error::Io(std::io::ErrorKind::TimedOut.into()))?
}

fn disposition(
    result: Result<Vec<CandidateDraft>, ClassifierFailure>,
) -> (Settlement, Option<ClassifierFailure>) {
    match result {
        Ok(drafts) => (Settlement::Complete(drafts), None),
        Err(failure @ (ClassifierFailure::Temporary | ClassifierFailure::Timeout)) => {
            (Settlement::Retry, Some(failure))
        }
        Err(failure @ (ClassifierFailure::Rejected | ClassifierFailure::InvalidEvidence)) => {
            (Settlement::Exhaust, Some(failure))
        }
    }
}
