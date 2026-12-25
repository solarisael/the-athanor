//! Authenticated, room-bound commands. The host owns the live session actors.
mod failure_map;
mod planes;
mod postgres;
mod vault_room;

pub use postgres::{PgHouse, postgres_house_id};
pub use vault_room::VaultHouse;

use chrono::Utc;
use failure_map::refuse;
use hearth::Transition;
use hearth_ids::{OperatorKey, RoomKey};
use protocol::{
    ClientCommand, ClientEnvelope, Failure, FailureClass, PROTOCOL_VERSION, RecallHit,
    ServerResponse, commands::memory::RecallQuery,
};

type F<T> = Result<T, Failure>;

const _: () =
    assert!(presence::PRESENCE_MAX_CLOSE_BODY_BYTES == origami::boats::PAPER_BOAT_MAX_BODY_BYTES);

#[derive(Clone)]
pub struct RoomIdentity {
    pub room: RoomKey,
    pub operator: Option<OperatorKey>,
}

#[derive(Clone)]
pub enum HouseBackend {
    Postgres(PgHouse),
    Vault(VaultHouse),
}

/// A missing wire operator never changes the authority attached by the host.
pub fn validate(identity: &RoomIdentity, frame: &ClientEnvelope) -> F<()> {
    let meta = &frame.meta;

    if frame.version != PROTOCOL_VERSION {
        return Err(refuse(
            FailureClass::InvalidInput,
            "unsupported_version",
            "Unsupported House protocol version",
        ));
    }
    if meta.room != identity.room || (meta.operator.is_some() && meta.operator != identity.operator)
    {
        return Err(refuse(
            FailureClass::Forbidden,
            "identity_mismatch",
            "Command does not belong to this room and operator",
        ));
    }
    if meta.max_hops == 0 {
        return Err(refuse(
            FailureClass::PreconditionFailed,
            "hop_limit",
            "Command hop limit reached",
        ));
    }
    if meta
        .expires_at
        .is_some_and(|expiry| expiry.as_utc() <= Utc::now())
    {
        return Err(refuse(
            FailureClass::Timeout,
            "expired",
            "Command has expired",
        ));
    }

    Ok(())
}

impl HouseBackend {
    pub fn identity(&self) -> &RoomIdentity {
        match self {
            Self::Postgres(pg) => &pg.identity,
            Self::Vault(vault) => &vault.identity,
        }
    }

    pub async fn execute(&self, frame: &ClientEnvelope) -> F<ServerResponse> {
        validate(self.identity(), frame)?;

        match &frame.command {
            ClientCommand::RecallQuery(request) => Ok(ServerResponse::Recall {
                hits: self.recall(request).await?,
            }),
            ClientCommand::PrepareContext { query, max_bytes } => {
                let limit = presence::RecallProfile::default()
                    .plan(query.as_str())
                    .limit();
                let hits = if limit == 0 {
                    Vec::new()
                } else {
                    let bound = u16::try_from(limit).map_err(failure_map::storage)?;
                    self.recall(&RecallQuery {
                        query: query.clone(),
                        limit: std::num::NonZeroU16::new(bound),
                    })
                    .await?
                };
                let text = presence::prepare(
                    &self.identity().room,
                    query.as_str(),
                    &hits,
                    usize::from(max_bytes.get()),
                );

                Ok(ServerResponse::ContextPrepared { text })
            }
            ClientCommand::Subscribe { .. }
            | ClientCommand::Unsubscribe { .. }
            | ClientCommand::ChatSay(_) => Err(refuse(
                FailureClass::NotPermitted,
                "live_session_required",
                "Command requires a live session",
            )),
            _ => match self {
                Self::Postgres(pg) => pg.execute(frame).await,
                Self::Vault(vault) => vault.execute(&frame.command).await,
            },
        }
    }

    async fn recall(&self, request: &RecallQuery) -> F<Vec<RecallHit>> {
        match self {
            Self::Postgres(pg) => pg.recall(request).await,
            Self::Vault(vault) => vault.recall(request).await,
        }
    }

    /// Record actor edges after the operation. Vault keeps only local runtime counters.
    pub async fn record(&self, changes: &[Transition]) -> F<()> {
        match self {
            Self::Postgres(pg) => pg.record(changes).await,
            Self::Vault(vault) => {
                vault.count(changes.len());
                Ok(())
            }
        }
    }

    pub async fn status(&self) -> F<ServerResponse> {
        let transitions = match self {
            Self::Postgres(pg) => pg.transitions().await?,
            Self::Vault(vault) => vault.transitions(),
        };

        Ok(ServerResponse::Insula { transitions })
    }
}

fn limit(request: &RecallQuery) -> usize {
    usize::from(request.limit.map_or(12, |n| n.get().min(100)))
}
