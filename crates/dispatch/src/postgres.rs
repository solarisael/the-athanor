use std::{path::Path, sync::Arc};

use akasha::{Actor, canon, recall::QueryVector, remember, spirits};
use dispatch_context::{Context, require_active_spirit};
use hearth::{StateAtom, Transition, machines::spirits::SpiritLifecycle};
use hearth_ids::{CommonsOrRoomKey, Rfc3339Timestamp, Slug};
use jev_client::JevClient;
use protocol::{
    ClientCommand as C, ClientEnvelope, FailureClass, RecallHit, ServerResponse as R,
    commands::memory::{RecallQuery, RememberWrite},
};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction};

use crate::{
    Embeddings, F, RoomIdentity,
    failure_map::{self, refuse, sql, storage},
    planes,
};

/// The host passes its canonical state root; paths never enter telemetry or NATS.
pub fn postgres_house_id(root: &Path) -> F<Slug> {
    let (root, _) = substrate_ops::state::configured_root(root.to_owned()).map_err(|_| {
        refuse(
            FailureClass::Configuration,
            "invalid_root",
            "House state directory must be absolute",
        )
    })?;
    let hash = format!("{:x}", Sha256::digest(root.as_os_str().as_encoded_bytes()));

    Slug::parse(format!("h{}", &hash[..32])).map_err(storage)
}

#[derive(Clone)]
pub struct PgHouse {
    pub(crate) pool: PgPool,
    fences: PgPool,
    pub(crate) identity: RoomIdentity,
    pub(crate) house_id: Slug,
    pub(crate) secret: [u8; 32],
    pub(crate) claims: planes::Claims,
    insula: insula::Insula,
    pub(crate) embeddings: Option<Embeddings>,
    pub(crate) jev_client: Option<Arc<JevClient>>,
}

impl PgHouse {
    pub fn new(pool: PgPool, identity: RoomIdentity, house_id: Slug, secret: [u8; 32]) -> Self {
        let insula = insula::Insula::new(pool.clone(), house_id.clone());
        // Organ stores open their own transactions. Never exhaust their pool
        // with callers waiting for a second connection under a SHARE lock.
        let fences = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .connect_lazy_with((*pool.connect_options()).clone());

        Self {
            pool,
            fences,
            identity,
            house_id,
            secret,
            claims: planes::Claims::default(),
            insula,
            embeddings: None,
            jev_client: None,
        }
    }

    fn actor(&self) -> F<Actor> {
        let operator = self.identity.operator.clone().ok_or_else(|| {
            refuse(
                FailureClass::Configuration,
                "operator_required",
                "Postgres room needs a trusted operator",
            )
        })?;

        Ok(Actor {
            room: self.identity.room.clone(),
            operator,
        })
    }

    pub(crate) async fn execute(&self, frame: &ClientEnvelope) -> F<R> {
        let actor = self.actor()?;

        match &frame.command {
            C::RememberWrite(write) => self.remember(&actor, write, frame.meta.expires_at).await,
            C::AmendMemory(request) => {
                let id = remember::amend(&self.pool, &actor, request)
                    .await
                    .map_err(failure_map::akasha)?;
                Ok(R::AmendMemory { id })
            }
            C::CanonWrite(request) => {
                let (id, change) =
                    canon::write(&self.pool, canon::Authority::Room(&actor), request)
                        .await
                        .map_err(failure_map::akasha)?;
                self.record(change.as_slice()).await?;

                Ok(R::CanonWrite { id })
            }
            C::SpiritStep(step) => {
                let pending = spirits::begin_step(&self.pool, &actor, step)
                    .await
                    .map_err(failure_map::akasha)?;
                let (spirit, change) = pending.commit().await.map_err(failure_map::akasha)?;
                self.record(change.as_slice()).await?;
                let state = SpiritLifecycle::parse(&spirit.status)
                    .ok_or_else(|| storage("spirit status"))?;

                Ok(R::SpiritStep {
                    room: actor.room,
                    state,
                })
            }
            C::WorkerStep(step) => {
                let (phase, changes) =
                    worker_store::step(self.begin(&actor).await?, &actor.room, step)
                        .await
                        .map_err(failure_map::worker)?;
                self.record(&changes).await?;

                Ok(R::WorkerStep { phase })
            }
            C::OrihonModeSet(request) => {
                let fence = self.fence(&actor, true).await?;
                let edge = recording::postgres(&self.pool, fence, &actor.room, request.mode)
                    .await
                    .map_err(failure_map::recording)?;
                self.record(&[edge]).await?;
                Ok(R::OrihonModeSet { mode: request.mode })
            }
            C::Commons(_)
            | C::Continuity(_)
            | C::Library(_)
            | C::Magic(_)
            | C::Quests(_)
            | C::Research(_)
            | C::Docket(_)
            | C::DocketSettleItem { .. } => self.organ(&actor, frame).await,
            _ => {
                // Admission only. The organ owns the lock through its write.
                require_active_spirit(&self.pool, &actor, false).await?;
                planes::execute(self, frame).await
            }
        }
    }

    async fn organ(&self, actor: &Actor, frame: &ClientEnvelope) -> F<R> {
        // Sleep and RoomStateSet take their own operator-bound exclusive locks.
        // Holding a second SHARE lock here would deadlock those transactions.
        let lock = match &frame.command {
            C::Continuity(protocol::commands::continuity::Command::Sleep { .. }) => false,
            C::Library(command) => !command.owns_spirit_lock(),
            _ => true,
        };
        let mut fence = self.fence(actor, lock).await?;
        let ctx = Context {
            pool: &self.pool,
            actor,
            house_id: &self.house_id,
            insula: &self.insula,
            frame,
        };
        let result = match &frame.command {
            C::Commons(command) => dispatch_commons::execute(&ctx, command, self.embed_client())
                .await
                .map(R::Commons),
            C::Continuity(command) => dispatch_continuity::execute(&ctx, command)
                .await
                .map(R::Continuity),
            C::Library(command) => dispatch_library::execute(&ctx, command)
                .await
                .map(R::Library),
            C::Magic(command) => dispatch_magic::execute(&ctx, command).await.map(R::Magic),
            C::Research(command) => dispatch_research::execute(&ctx, command, &mut fence)
                .await
                .map(R::Research),
            _ => planes::quests(self, &ctx).await,
        };
        drop(fence);
        let reply = result?;
        dispatch_commons::refresh_lesson(&ctx, self.embeddings.as_ref(), &reply).await;
        Ok(reply)
    }

    /// Lock the active operator binding for writes whose stores only take a room key.
    pub(crate) async fn begin(&self, actor: &Actor) -> F<Transaction<'static, Postgres>> {
        let mut tx = self.pool.begin().await.map_err(sql)?;
        require_active_spirit(&mut *tx, actor, true).await?;

        Ok(tx)
    }

    async fn fence(&self, actor: &Actor, lock: bool) -> F<Transaction<'static, Postgres>> {
        let mut fence = self.fences.begin().await.map_err(sql)?;
        require_active_spirit(&mut *fence, actor, lock).await?;
        Ok(fence)
    }

    pub(crate) async fn prepare_context(
        &self,
        request: &protocol::commands::PrepareContext,
    ) -> F<String> {
        let actor = &self.actor()?;
        let mut profile = dispatch_library::recall_profile(&self.pool, actor).await?;
        let mut opening =
            dispatch_library::prepare::opening(&self.pool, actor, request, &profile).await?;
        let mut jev = self.jev_client.as_deref().map(JevClient::turn);
        dispatch_library::prepare::intent(request, &mut profile);
        let index =
            project_context::prepare(&self.pool, actor, &mut opening.rest, &mut profile, &mut jev)
                .await?;
        opening.reserve_index(index);
        let request = &opening.rest;
        let query = &request.query;
        let context = dispatch_library::prepare::context(
            &actor.room,
            request,
            profile,
            jev,
            |name| {
                dispatch_library::prepare::lessons(
                    &self.pool,
                    actor,
                    name,
                    request,
                    self.embed_client(),
                )
            },
            |bound, mode, jev| async move {
                let vector = QueryVector::optional(self.embed_client(), query).await;
                let hits = self
                    .recall_prepared(
                        &RecallQuery {
                            include_neighbors: false,
                            query: query.clone(),
                            limit: Some(bound),
                        },
                        vector.as_ref(),
                    )
                    .await?;
                let cards = dispatch_library::prepare::cards(
                    &self.pool,
                    actor,
                    request,
                    mode,
                    vector.as_ref(),
                )
                .await?;
                let (hits, cards) = tokio::join!(
                    jev_client::refine_hits(jev, query.as_str(), hits),
                    jev_client::refine_cards(jev, query.as_str(), cards),
                );
                Ok((hits, cards))
            },
            |()| self.past(query.as_str()),
        )
        .await?;

        Ok(opening.finish(context))
    }

    pub(crate) async fn past(&self, query: &str) -> F<Vec<presence::PastTurn>> {
        let actor = self.actor()?;
        let _fence = self.fence(&actor, true).await?;
        dispatch_research::past(&orihon::PgArchive::new(&self.pool, &actor.room), query).await
    }

    async fn remember(
        &self,
        actor: &Actor,
        write: &RememberWrite,
        expires_at: Option<Rfc3339Timestamp>,
    ) -> F<R> {
        let mut tx = self.begin(actor).await?;
        let mut saved = None;

        let (id, change) = match write {
            RememberWrite::Lesson(lesson) => {
                let actor_scope = CommonsOrRoomKey::Room(actor.room.clone());
                let target_scope = lesson_target_scope(actor, lesson.room.as_ref())?;

                let row = lessons::store::remember(&mut tx, &actor_scope, &target_scope, lesson)
                    .await
                    .map_err(sql)?;
                let id = row.id;
                saved = Some(row);
                (id, None)
            }
            RememberWrite::Memory { .. } => remember::write(&mut tx, actor, write, None)
                .await
                .map_err(failure_map::akasha)?,
        };

        tx.commit().await.map_err(sql)?;
        // A telemetry failure is still reported, but must not cost the memory its vector.
        let recorded = self.record(change.as_slice()).await;

        if let RememberWrite::Memory { body, .. } = write {
            self.embed_memory(id, body, expires_at).await;
        }
        if let Some(row) = saved {
            dispatch_commons::embed_lesson(self.embeddings.as_ref(), row, expires_at).await;
        }
        recorded?;

        Ok(R::RememberWrite { id: id.to_string() })
    }

    pub(crate) async fn recall(&self, request: &RecallQuery) -> F<Vec<RecallHit>> {
        let vector = QueryVector::optional(self.embed_client(), &request.query).await;
        self.recall_prepared(request, vector.as_ref()).await
    }

    async fn recall_prepared(
        &self,
        request: &RecallQuery,
        vector: Option<&QueryVector<'_>>,
    ) -> F<Vec<RecallHit>> {
        let actor = self.actor()?;
        let found = self.search(&actor, request, vector).await?;
        let mut neighbors = if request.include_neighbors {
            let ids = found
                .memories
                .iter()
                .map(|hit| hearth_ids::PositiveId::parse(hit.id))
                .collect::<Result<Vec<_>, _>>()
                .map_err(storage)?;
            let rows = memory_threads::neighbors(&self.pool, &actor, &ids)
                .await
                .map_err(storage)?;
            dispatch_continuity::by_memory(rows)?
        } else {
            Default::default()
        };
        let memories = found.memories.into_iter().map(|hit| RecallHit {
            amendments: hit.amendments,
            neighbors: neighbors.remove(&hit.id).unwrap_or_default(),
            id: hit.id.to_string(),
            title: hit.title,
            excerpt: hit.excerpt,
            score: hit.score,
        });
        // Canon records have a separate identity space and no relevance score.
        let canon = found.canon.into_iter().map(|entity| RecallHit {
            amendments: Vec::new(),
            neighbors: Vec::new(),
            id: format!("canon:{}", entity.id),
            title: entity.term_key,
            excerpt: entity.summary,
            score: 0.0,
        });

        Ok(memories.chain(canon).take(crate::limit(request)).collect())
    }

    pub(crate) async fn record(&self, changes: &[Transition]) -> F<()> {
        dispatch_context::record(&self.insula, changes).await
    }

    pub(crate) async fn transitions(&self) -> F<u64> {
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM insula_transition_houses WHERE house_id=$1")
                .bind(self.house_id.as_str())
                .fetch_one(&self.pool)
                .await
                .map_err(sql)?;

        u64::try_from(count).map_err(storage)
    }
}

fn lesson_target_scope(
    actor: &Actor,
    room: Option<&CommonsOrRoomKey>,
) -> F<CommonsOrRoomKey> {
    match room {
        None => Ok(CommonsOrRoomKey::Room(actor.room.clone())),
        Some(CommonsOrRoomKey::Commons) => Ok(CommonsOrRoomKey::Commons),
        Some(CommonsOrRoomKey::Room(target)) if *target == actor.room => {
            Ok(CommonsOrRoomKey::Room(actor.room.clone()))
        }
        Some(CommonsOrRoomKey::Room(_)) => Err(failure_map::refuse(
            protocol::FailureClass::NotPermitted,
            "lesson_wrong_room",
            "lesson belongs to another room",
        )),
    }
}
