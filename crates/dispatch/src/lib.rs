//! Authenticated, room-bound commands. The host owns the live session actors.
mod failure_map;
mod planes;
mod postgres;
mod semantic;
mod vault_room;

pub use postgres::{PgHouse, postgres_house_id};
pub use vault_room::VaultHouse;

pub use dispatch_context::{RoomIdentity, validate};
use failure_map::refuse;
use hearth::Transition;
use protocol::{
    ClientCommand, ClientEnvelope, Failure, FailureClass, RecallHit, ServerResponse,
    commands::memory::RecallQuery,
};

type F<T> = Result<T, Failure>;

const _: () =
    assert!(presence::PRESENCE_MAX_CLOSE_BODY_BYTES == origami::boats::PAPER_BOAT_MAX_BODY_BYTES);

#[derive(Clone)]
pub enum HouseBackend {
    Postgres(PgHouse),
    Vault(VaultHouse),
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
                let (hits, past) = if limit == 0 {
                    (Vec::new(), Vec::new())
                } else {
                    let bound = u16::try_from(limit).map_err(failure_map::storage)?;
                    let hits = self
                        .recall(&RecallQuery {
                            include_neighbors: false,
                            query: query.clone(),
                            limit: std::num::NonZeroU16::new(bound),
                        })
                        .await?;
                    let past = match self {
                        Self::Postgres(pg) => pg.past(query.as_str()).await?,
                        Self::Vault(vault) => {
                            dispatch_research::past(&vault.archive, query.as_str()).await?
                        }
                    };
                    (hits, past)
                };
                let text = presence::prepare(
                    &self.identity().room,
                    query.as_str(),
                    &hits,
                    &past,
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
