//! Room identity as the registry holds it, and the policy context preparation applies.
use akasha::spirits::{self, Profile};
use dispatch_context::{Context, refuse, storage};
use hearth::{StateAtom, machines::spirits::SpiritLifecycle};
use hearth_ids::{OperatorKey, RoomKey};
use presence::{Mode, RecallProfile, recall::MAX_CANDIDATES};
use protocol::{
    FailureClass,
    commands::library::{RecallMode, RecallPolicy, Reply, RoomState, RoomStateSet},
};

use crate::F;

pub(crate) async fn read(ctx: &Context<'_>) -> F<Reply> {
    let row = spirits::profile(ctx.pool, ctx.actor)
        .await
        .map_err(dispatch_context::akasha)?;

    Ok(Reply::RoomStateRead { state: state(row)? })
}

pub(crate) async fn set(ctx: &Context<'_>, request: &RoomStateSet) -> F<Reply> {
    if request.operator_name.is_none() && request.embodied_spirit.is_none() {
        return Err(refuse(
            FailureClass::InvalidInput,
            "empty_room_state",
            "Give an operator name or an embodied spirit",
        ));
    }

    let row = spirits::rename(
        ctx.pool,
        ctx.actor,
        request.embodied_spirit.as_ref(),
        request.operator_name.as_ref(),
    )
    .await
    .map_err(dispatch_context::akasha)?;

    Ok(Reply::RoomStateSet { state: state(row)? })
}

fn state(row: Profile) -> F<RoomState> {
    Ok(RoomState {
        room: RoomKey::parse(row.room).map_err(storage)?,
        operator: Some(OperatorKey::parse(row.operator_key).map_err(storage)?),
        operator_name: Some(row.operator_name),
        embodied_spirit: Some(row.spirit_name),
        lifecycle: SpiritLifecycle::parse(&row.status).ok_or_else(|| storage("spirit status"))?,
    })
}

/// Rooms store no override: `prepare_context` always plans with this default profile.
pub(crate) fn recall_policy() -> F<Reply> {
    let requested_mode = match RecallProfile::default().requested {
        None => RecallMode::Auto,
        Some(Mode::Conversation) => RecallMode::Conversation,
        Some(Mode::Work) => RecallMode::Work,
        Some(Mode::Mixed) => RecallMode::Mixed,
        Some(Mode::Quiet) => RecallMode::Quiet,
    };

    Ok(Reply::RecallPolicyRead {
        policy: RecallPolicy {
            requested_mode,
            max_candidates: u16::try_from(MAX_CANDIDATES).map_err(storage)?,
        },
    })
}
