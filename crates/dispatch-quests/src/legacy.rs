//! The original `docket` and `docket_settle_item` commands. Claiming here is
//! what puts a lease into [`Authority`] for later reports.

use crate::Authority;
use dispatch_context::{Context, refuse, sql, storage};
use docket::{Docket, Error, Receipt};
use hearth_ids::PositiveId;
use protocol::{Failure, FailureClass, ServerResponse, commands::planes::DocketAction};

pub async fn docket(
    ctx: &Context<'_>,
    authority: &Authority<'_>,
    action: &DocketAction,
    review_attempt: Option<PositiveId>,
) -> Result<ServerResponse, Failure> {
    let (mut quest_id, submitted) = target(action);
    let named = submitted.or(review_attempt);
    let lease = authority.lease(submitted).await;
    let retry_key = crate::retry_key(ctx)?;
    let request = authority.request(ctx, &retry_key, lease.as_ref(), review_attempt);

    let (receipt, changes) = Docket::new(ctx.pool)
        .execute_with_transitions(&request, action)
        .await
        .map_err(docket_error)?;

    let mut attempt_id = named.map(PositiveId::get);
    match receipt {
        Receipt::Posted(id) => quest_id = Some(id),
        Receipt::Claimed(claim) => {
            attempt_id = Some(claim.attempt_id);
            // A replayed claim carries no token; keep the one already held.
            if let Some(token) = claim.lease_token() {
                let mut leases = authority.leases.lock().await;
                leases.insert(claim.attempt_id, token.clone());
            }
        }
        Receipt::Submitted(_) | Receipt::Abandoned(_) | Receipt::Reviewed { .. } => {}
    }
    ctx.record(&changes).await?;

    Ok(ServerResponse::Docket {
        quest_id: quest_id.ok_or_else(|| storage(Error::InvalidState))?,
        attempt_id,
    })
}

/// The quest an action names, and the attempt whose lease it spends.
fn target(action: &DocketAction) -> (Option<i64>, Option<PositiveId>) {
    match action {
        DocketAction::PostQuest { .. } => (None, None),
        DocketAction::Submit {
            quest_id,
            attempt_id,
            ..
        } => (Some(quest_id.get()), Some(*attempt_id)),
        DocketAction::Claim { quest_id }
        | DocketAction::Abandon { quest_id, .. }
        | DocketAction::SettleItem { quest_id, .. } => (Some(quest_id.get()), None),
    }
}

fn docket_error(error: Error) -> Failure {
    match error {
        Error::Database(e) => sql(e),
        Error::Unauthorized => refuse(
            FailureClass::Forbidden,
            "docket_unauthorized",
            "Room is not authorized for this Docket action",
        ),
        Error::NotFound => refuse(
            FailureClass::NotFound,
            "docket_not_found",
            "Docket record not found",
        ),
        Error::InvalidTransition => refuse(
            FailureClass::IllegalTransition,
            "docket_illegal_transition",
            "Docket quest cannot perform that transition in its current state",
        ),
        Error::InvalidState => refuse(
            FailureClass::PreconditionFailed,
            "docket_invalid_state",
            "Docket quest state does not satisfy this operation",
        ),
        Error::MissingAcceptance => refuse(
            FailureClass::PreconditionFailed,
            "docket_missing_acceptance",
            "Docket quest has missing acceptance criteria",
        ),
        Error::StaleLease => refuse(
            FailureClass::Conflict,
            "docket_stale_lease",
            "Docket lease is stale or no longer held by this session",
        ),
        Error::Conflict => refuse(
            FailureClass::Conflict,
            "docket_conflict",
            "Docket record conflicted with a concurrent update",
        ),
    }
}
