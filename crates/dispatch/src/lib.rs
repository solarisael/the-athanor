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
                let (profile, hits, past) = match self {
                    Self::Postgres(pg) => pg.prepare_inputs(query).await?,
                    Self::Vault(vault) => vault.prepare_inputs(query).await?,
                };
                let text = presence::prepare_with_profile(
                    &self.identity().room,
                    &profile,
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

pub(crate) async fn prepare_evidence<FR, FP>(
    profile: presence::RecallProfile,
    query: &hearth_ids::NonEmptyText<512>,
    recall: impl FnOnce(std::num::NonZeroU16) -> FR,
    past: impl FnOnce(()) -> FP,
) -> F<(presence::RecallProfile, Vec<RecallHit>, Vec<presence::PastTurn>)>
where
    FR: std::future::Future<Output = F<Vec<RecallHit>>>,
    FP: std::future::Future<Output = F<Vec<presence::PastTurn>>>,
{
    let Some(bound) = std::num::NonZeroU16::new(
        u16::try_from(profile.plan(query.as_str()).limit()).map_err(failure_map::storage)?,
    ) else {
        return Ok((profile, Vec::new(), Vec::new()));
    };
    let hits = recall(bound).await?;
    let past = past(()).await?;
    Ok((profile, hits, past))
}
