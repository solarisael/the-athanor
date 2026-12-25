//! Docket reading and reporting doors. The Host lends its credentials to a
//! report; reads need only the caller's room.

mod legacy;

pub use legacy::docket;

use dispatch_context::{Context, refuse, storage};
use docket::{Actor, Docket, Error, Page, Receipt, Request};
use hearth::{StateAtom, machines::docket::QuestState};
use hearth_ids::{NonEmptyText, PositiveId, Sha256Hex};
use protocol::{
    Failure, FailureClass,
    commands::{
        planes::DocketAction,
        quests::{Command, EvidenceQuery, Reply, Report, ReportOutcome},
    },
};
use std::collections::HashMap;
use tokio::sync::Mutex;

/// Host-held secrets. None of them may appear in a reply or a failure.
pub struct Authority<'a> {
    pub session: &'a NonEmptyText<256>,
    pub capability: &'a NonEmptyText<256>,
    /// Lease tokens by attempt, kept since this session claimed the quest.
    pub leases: &'a Mutex<HashMap<i64, Sha256Hex>>,
}

impl<'a> Authority<'a> {
    async fn lease(&self, attempt: Option<PositiveId>) -> Option<Sha256Hex> {
        self.leases.lock().await.get(&attempt?.get()).cloned()
    }

    fn request(
        &self,
        ctx: &'a Context<'_>,
        retry_key: &'a NonEmptyText<256>,
        lease_token: Option<&'a Sha256Hex>,
        review_attempt: Option<PositiveId>,
    ) -> Request<'a> {
        Request {
            actor: Actor {
                room: &ctx.actor.room,
                session: self.session,
                capability: self.capability,
            },
            retry_key,
            lease_token,
            review_attempt,
        }
    }
}

fn retry_key(ctx: &Context<'_>) -> Result<NonEmptyText<256>, Failure> {
    NonEmptyText::parse(ctx.frame.meta.request_id.to_string()).map_err(storage)
}

pub async fn execute(
    ctx: &Context<'_>,
    authority: &Authority<'_>,
    command: &Command,
) -> Result<Reply, Failure> {
    let docket = Docket::new(ctx.pool);

    match command {
        Command::QuestBoard {
            states,
            after,
            limit,
        } => {
            let page = Page {
                after: *after,
                limit: *limit,
            };
            let quests = docket
                .board(&ctx.actor.room, states, page)
                .await
                .map_err(refusal)?;

            Ok(Reply::QuestBoard { quests })
        }
        Command::QuestEvidence(query) => evidence(ctx, &docket, query).await.map_err(refusal),
        Command::QuestReport {
            quest_id,
            attempt_id,
            report,
        } => {
            let outcome = file(ctx, &docket, authority, (*quest_id, *attempt_id), report).await?;

            Ok(Reply::QuestReport {
                quest_id: *quest_id,
                attempt_id: *attempt_id,
                outcome,
            })
        }
    }
}

async fn evidence(
    ctx: &Context<'_>,
    docket: &Docket<'_>,
    query: &EvidenceQuery,
) -> Result<Reply, Error> {
    let room = &ctx.actor.room;
    let id = query.quest_id;
    let page = |after| Page {
        after,
        limit: query.limit,
    };

    let quest = docket.quest(room, id, query.attempt_id).await?;
    let attempt = quest.attempt.as_ref().map(|holder| holder.attempt_id);

    Ok(Reply::QuestEvidence {
        attempts: docket.attempts(room, id, page(query.after_attempt)).await?,
        items: docket
            .items(room, id, attempt, page(query.after_item))
            .await?,
        progress: docket
            .progress_evidence(room, id, page(query.after_progress))
            .await?,
        events: docket.events(room, id, page(query.after_event)).await?,
        quest: Box::new(quest),
    })
}

async fn file(
    ctx: &Context<'_>,
    docket: &Docket<'_>,
    authority: &Authority<'_>,
    (quest_id, attempt_id): (PositiveId, PositiveId),
    report: &Report,
) -> Result<ReportOutcome, Failure> {
    let retry_key = retry_key(ctx)?;
    let lease = authority.lease(Some(attempt_id)).await;
    let request = authority.request(ctx, &retry_key, lease.as_ref(), Some(attempt_id));

    let action = match report {
        Report::Progress { body } => {
            let progress_id = docket
                .progress(&request, quest_id, attempt_id, body)
                .await
                .map_err(refusal)?;

            return Ok(ReportOutcome::Progress { progress_id });
        }
        Report::Submit { summary } => DocketAction::Submit {
            quest_id,
            attempt_id,
            summary: summary.clone(),
        },
        Report::SettleItem { item_id, verdict } => DocketAction::SettleItem {
            quest_id,
            item_id: *item_id,
            verdict: *verdict,
        },
    };
    let (receipt, changes) = docket
        .execute_with_transitions(&request, &action)
        .await
        .map_err(refusal)?;
    ctx.record(&changes).await?;

    outcome(receipt).ok_or_else(|| storage(Error::InvalidState))
}

fn outcome(receipt: Receipt) -> Option<ReportOutcome> {
    match receipt {
        Receipt::Submitted(_) => Some(ReportOutcome::Submitted {}),
        Receipt::Reviewed {
            transition,
            successor,
        } => Some(ReportOutcome::Reviewed {
            state: transition.map_or(Some(QuestState::Submitted), |edge| {
                QuestState::parse(edge.to)
            })?,
            successor_id: successor,
        }),
        _ => None,
    }
}

fn refusal(error: Error) -> Failure {
    let (class, code, message) = match error {
        Error::NotFound => (
            FailureClass::NotFound,
            "quest_absent",
            "Quest or attempt is not available in this room.",
        ),
        Error::Unauthorized => (
            FailureClass::Forbidden,
            "quest_authority",
            "This room may not take that action on the quest.",
        ),
        Error::StaleLease => (
            FailureClass::PreconditionFailed,
            "stale_lease",
            "This session holds no live lease on the attempt.",
        ),
        Error::Conflict => (
            FailureClass::Conflict,
            "quest_conflict",
            "The report conflicts with one already filed.",
        ),
        Error::InvalidTransition => (
            FailureClass::IllegalTransition,
            "invalid_transition",
            "The quest state does not allow this report.",
        ),
        error => return storage(error),
    };

    refuse(class, code, message)
}
