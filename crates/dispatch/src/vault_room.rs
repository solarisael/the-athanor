//! File-backed rooms expose only operations with a lossless local representation.
use crate::{
    F, RoomIdentity,
    failure_map::{refuse, storage, vault},
};
use hearth_ids::{CommonsOrRoomKey, VisibilityScope};
use protocol::{
    ClientCommand as C, FailureClass, RecallHit, ServerResponse as R,
    commands::memory::{RecallQuery, RememberWrite},
};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::task::spawn_blocking;

#[derive(Clone)]
pub struct VaultHouse {
    pub(crate) identity: RoomIdentity,
    notes: vault::VaultHouse,
    modes: Arc<recording::ModeLog>,
    pub(crate) archive: orihon::FileArchive,
    transitions: Arc<AtomicU64>,
}

impl VaultHouse {
    pub fn open(root: &Path, identity: RoomIdentity) -> F<Self> {
        let notes = vault::VaultHouse::open(root, &identity.room).map_err(vault)?;
        let modes = Arc::new(recording::ModeLog::open(root, &identity.room).map_err(storage)?);
        Ok(Self {
            archive: orihon::FileArchive::new(root, &identity.room),
            identity,
            notes,
            modes,
            transitions: Arc::default(),
        })
    }

    pub(crate) async fn prepare_context(
        &self,
        request: &protocol::commands::PrepareContext,
    ) -> F<String> {
        let raw = self.modes.recall_mode().await.map_err(storage)?;
        let mut profile = dispatch_library::profile_for(dispatch_library::parse_mode(&raw));
        dispatch_library::prepare::intent(request, &mut profile);
        let opening =
            dispatch_library::prepare::vault_opening(&self.archive, &self.modes, request, &profile)
                .await?;
        let request = &opening.rest;
        let query = &request.query;
        let context = dispatch_library::prepare::context(
            &self.identity.room,
            request,
            profile,
            None,
            |_| async { Ok(String::new()) },
            |bound, _, _| async move {
                let hits = self
                    .recall(&RecallQuery {
                        include_neighbors: false,
                        query: query.clone(),
                        limit: Some(bound),
                    })
                    .await?;
                Ok((hits, Vec::new()))
            },
            |()| dispatch_research::past(&self.archive, query.as_str()),
        )
        .await?;

        Ok(opening.finish(context))
    }

    pub(crate) async fn recall(&self, request: &RecallQuery) -> F<Vec<RecallHit>> {
        let notes = self.notes.clone();
        let limit = crate::limit(request);
        let query = request.query.clone();
        let search = spawn_blocking(move || notes.recall(query.as_str(), limit))
            .await
            .map_err(storage)?
            .map_err(vault)?;

        if !search.warnings.is_empty() {
            eprintln!(
                "Vault search in {} reported {} warnings",
                self.identity.room,
                search.warnings.len()
            );
        }

        Ok(search.hits)
    }

    pub(crate) async fn execute(&self, command: &C) -> F<R> {
        let notes = self.notes.clone();
        match command {
            C::RememberWrite(RememberWrite::Memory {
                room,
                title,
                body,
                scope: VisibilityScope::Private {},
                event_date: None,
                supersedes: None,
            }) if room.as_ref().is_none_or(|target| matches!(target, CommonsOrRoomKey::Room(key) if *key == self.identity.room)) => {
                let (title, body) = (title.clone(), body.clone());
                let id = spawn_blocking(move || notes.remember(title.as_str(), body.as_str()))
                    .await
                    .map_err(storage)?
                    .map_err(vault)?;

                Ok(R::RememberWrite { id })
            }
            C::WorkerStep(step) => {
                let step = step.clone();
                let (phase, changes) = spawn_blocking(move || notes.worker_step(&step))
                    .await
                    .map_err(storage)?
                    .map_err(vault)?;
                self.count(changes.len());

                Ok(R::WorkerStep { phase })
            }
            C::Commons(protocol::commands::commons::Command::StructuralCheck(request)) => {
                dispatch_commons::structural_check(request).await.map(R::Commons)
            }
            C::Library(command) => {
                let raw = self.modes.recall_mode().await.map_err(storage)?;
                let current = dispatch_library::parse_mode(&raw);
                let (reply, updated) =
                    dispatch_library::vault_command(&self.identity, current, command)?;
                self.modes
                    .maybe_set_recall_mode(updated.map(dispatch_library::mode_tag))
                    .await
                    .map_err(storage)?;
                Ok(R::Library(reply))
            }
            C::Research(request) => dispatch_research::vault(
                &self.archive, &self.modes, &self.identity.room, request,
            ).await.map(R::Research),
            C::OrihonModeSet(request) => {
                self.modes
                    .set(request.mode, &self.archive)
                    .await
                    .map_err(crate::failure_map::recording)?;
                self.count(1);

                Ok(R::OrihonModeSet { mode: request.mode })
            }
            _ => Err(refuse(
                FailureClass::Configuration,
                "postgres_required",
                "This command requires a Postgres House",
            )),
        }
    }

    pub(crate) fn count(&self, changes: usize) {
        self.transitions
            .fetch_add(changes as u64, Ordering::Relaxed);
    }

    pub(crate) fn transitions(&self) -> u64 {
        self.transitions.load(Ordering::Relaxed)
    }
}
