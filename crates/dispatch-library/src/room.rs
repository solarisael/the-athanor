//! Room identity as the registry holds it, and the policy context preparation applies.
use akasha::{
    documents,
    spirits::{self, Profile},
};
use dispatch_context::{Context, RoomIdentity, refuse, storage};
use hearth::{StateAtom, machines::spirits::SpiritLifecycle};
use hearth_ids::{OperatorKey, RoomKey, Slug};
use presence::{Mode, RecallProfile, recall::MAX_CANDIDATES};
use protocol::{
    FailureClass,
    commands::library::{Command, RecallMode, RecallPolicy, Reply, RoomState, RoomStateSet},
};
use serde::{Deserialize, Serialize};

use crate::F;

#[derive(Serialize, Deserialize)]
struct StoredRecallMode {
    mode: RecallMode,
}

fn recall_key() -> F<Slug> {
    Slug::parse("recall-mode").map_err(storage)
}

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

pub fn policy_for(requested_mode: RecallMode) -> F<RecallPolicy> {
    Ok(RecallPolicy {
        requested_mode,
        max_candidates: u16::try_from(MAX_CANDIDATES).map_err(storage)?,
    })
}

pub fn profile_for(mode: RecallMode) -> RecallProfile {
    let requested = match mode {
        RecallMode::Auto => None,
        RecallMode::Conversation => Some(Mode::Conversation),
        RecallMode::Work => Some(Mode::Work),
        RecallMode::Mixed => Some(Mode::Mixed),
        RecallMode::Quiet => Some(Mode::Quiet),
    };
    RecallProfile {
        requested,
        ..RecallProfile::default()
    }
}

pub fn parse_mode(raw: &str) -> RecallMode {
    match raw {
        "conversation" => RecallMode::Conversation,
        "work" => RecallMode::Work,
        "mixed" => RecallMode::Mixed,
        "quiet" => RecallMode::Quiet,
        _ => RecallMode::Auto,
    }
}

pub const fn mode_tag(mode: RecallMode) -> &'static str {
    match mode {
        RecallMode::Auto => "auto",
        RecallMode::Conversation => "conversation",
        RecallMode::Work => "work",
        RecallMode::Mixed => "mixed",
        RecallMode::Quiet => "quiet",
    }
}

pub async fn recall_mode(pool: &sqlx::PgPool, actor: &akasha::Actor) -> F<RecallMode> {
    let stored: Option<StoredRecallMode> = documents::setting(pool, actor, &recall_key()?)
        .await
        .map_err(dispatch_context::akasha)?;
    Ok(stored.map_or(RecallMode::Auto, |entry| entry.mode))
}

pub async fn recall_profile(pool: &sqlx::PgPool, actor: &akasha::Actor) -> F<RecallProfile> {
    Ok(profile_for(recall_mode(pool, actor).await?))
}

pub(crate) async fn recall_policy(ctx: &Context<'_>) -> F<Reply> {
    let mode = recall_mode(ctx.pool, ctx.actor).await?;
    Ok(Reply::RecallPolicyRead {
        policy: policy_for(mode)?,
    })
}

pub(crate) async fn set_recall_policy(ctx: &Context<'_>, mode: RecallMode) -> F<Reply> {
    documents::set_setting(ctx.pool, ctx.actor, &recall_key()?, &StoredRecallMode { mode })
        .await
        .map_err(dispatch_context::akasha)?;
    Ok(Reply::RecallPolicySet {
        policy: policy_for(mode)?,
    })
}

pub fn vault_command(
    identity: &RoomIdentity,
    current_mode: RecallMode,
    command: &Command,
) -> F<(Reply, Option<RecallMode>)> {
    match command {
        Command::RoomStateRead {} => Ok((
            Reply::RoomStateRead {
                state: RoomState {
                    room: identity.room.clone(),
                    operator: identity.operator.clone(),
                    operator_name: None,
                    embodied_spirit: None,
                    lifecycle: SpiritLifecycle::Active,
                },
            },
            None,
        )),
        Command::RecallPolicyRead {} => Ok((
            Reply::RecallPolicyRead {
                policy: policy_for(current_mode)?,
            },
            None,
        )),
        Command::RecallPolicySet { mode } => Ok((
            Reply::RecallPolicySet {
                policy: policy_for(*mode)?,
            },
            Some(*mode),
        )),
        _ => Err(refuse(
            FailureClass::Configuration,
            "postgres_required",
            "This command requires a Postgres House",
        )),
    }
}
