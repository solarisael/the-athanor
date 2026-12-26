//! Canon, design catalogue, spellbook, worker notebook, room state and Recall policy doors.
//! The caller holds the active-spirit lock, except where `owns_spirit_lock` says not to.
pub mod prepare;
mod room;
pub use room::{mode_tag, parse_mode, profile_for, recall_mode, recall_profile, vault_command};
mod spellbook;

use akasha::{
    canon::{self, Entity, Lookup},
    designs,
};
use dispatch_context::{Context, refuse, storage};
use familiar_continuity::Error as FamiliarError;
use hearth::{StateAtom, machines::authority::RecordAuthority};
use hearth_ids::Rfc3339Timestamp;
use protocol::{
    Failure, FailureClass,
    commands::library::{
        CanonEntity, CanonRead, CanonSelector, Command, DesignDoc, DesignDocCount, DesignDocRead,
        DesignDocWrite, Reply,
    },
};

type F<T> = Result<T, Failure>;

pub async fn execute(ctx: &Context<'_>, command: &Command) -> F<Reply> {
    match command {
        Command::CanonRead(request) => read_canon(ctx, request).await,
        Command::DesignDocRead(request) => read_designs(ctx, request).await,
        Command::DesignDocWrite(request) => write_design(ctx, request).await,
        Command::SpellbookWrite { scope, page } => spellbook::write(ctx, scope, page).await,
        Command::FamiliarStatus {} => spellbook::status(ctx).await,
        Command::WorkerNotebookAppend(request) => {
            let entry_id = worker_store::notebooks::append(ctx.pool, &ctx.actor.room, request)
                .await
                .map_err(dispatch_context::sql)?;
            Ok(Reply::WorkerNotebookAppend { entry_id })
        }
        Command::WorkerNotebookRead(request) => {
            let (entries, more) = worker_store::notebooks::read(ctx.pool, &ctx.actor.room, request)
                .await
                .map_err(dispatch_context::sql)?;
            Ok(Reply::WorkerNotebookRead { entries, more })
        }
        Command::RoomStateRead {} => room::read(ctx).await,
        Command::RoomStateSet(request) => room::set(ctx, request).await,
        Command::RecallPolicyRead {} => room::recall_policy(ctx).await,
        Command::RecallPolicySet { mode } => room::set_recall_policy(ctx, *mode).await,
        Command::FamiliarContinuityRead { familiar_id, limit } => {
            let persistent = familiar_continuity::is_persistent(
                ctx.pool,
                &ctx.actor.room,
                familiar_id.as_str(),
            )
            .await
            .map_err(storage)?;
            let notes = familiar_continuity::read_notes(
                ctx.pool,
                &ctx.actor.room,
                familiar_id.as_str(),
                limit.map_or(20, |n| n.get()),
            )
            .await
            .map_err(storage)?;
            Ok(Reply::FamiliarContinuityRead { persistent, notes })
        }
        Command::FamiliarContinuityWrite {
            familiar_id,
            kind,
            body,
            project,
        } => {
            let id = familiar_continuity::write_note(
                ctx.pool,
                &ctx.actor.room,
                familiar_id.as_str(),
                *kind,
                body.as_str(),
                project.as_ref(),
            )
            .await
            .map_err(|err| match err {
                FamiliarError::NotPersistent => refuse(
                    FailureClass::Forbidden,
                    "familiar_not_persistent",
                    "Familiar is not opted into persistent continuity in this room's spellbook",
                ),
                other => storage(other),
            })?;
            Ok(Reply::FamiliarContinuityWrite { id })
        }
        Command::FamiliarContinuityPrune {
            familiar_id,
            keep_latest,
        } => {
            let deleted = familiar_continuity::prune_notes(
                ctx.pool,
                &ctx.actor.room,
                familiar_id.as_str(),
                keep_latest.unwrap_or(0),
            )
            .await
            .map_err(storage)?;
            Ok(Reply::FamiliarContinuityPrune { deleted })
        }
    }
}

async fn read_canon(ctx: &Context<'_>, request: &CanonRead) -> F<Reply> {
    let key = match &request.selector {
        CanonSelector::Id { id } => Lookup::Id(*id),
        CanonSelector::Name { name } => Lookup::Name(name),
        CanonSelector::Subject { subject, name } => Lookup::Subject(subject, name.as_ref()),
    };
    let rows = canon::read(ctx.pool, ctx.actor, key, request.include_history)
        .await
        .map_err(dispatch_context::akasha)?;

    Ok(Reply::CanonRead {
        entities: rows.into_iter().map(entity).collect::<F<_>>()?,
    })
}

fn entity(row: Entity) -> F<CanonEntity> {
    Ok(CanonEntity {
        id: row.id,
        owner: row.owner,
        subject: row.subject,
        name: row.term_key,
        entity_type: row.entity_type,
        summary: row.summary,
        authority: authority(&row.authority_state)?,
        superseded_by: row.superseded_by,
    })
}

async fn read_designs(ctx: &Context<'_>, request: &DesignDocRead) -> F<Reply> {
    let limit = request.limit.map_or(12, |limit| limit.get());
    let rows = designs::read(ctx.pool, ctx.actor, request, limit)
        .await
        .map_err(dispatch_context::akasha)?;
    let counts = designs::taxonomy(ctx.pool, ctx.actor, request)
        .await
        .map_err(dispatch_context::akasha)?;

    Ok(Reply::DesignDocRead {
        documents: rows.into_iter().map(design).collect::<F<_>>()?,
        taxonomy: counts
            .into_iter()
            .map(|(doc_type, count)| DesignDocCount {
                doc_type: doc_type.0,
                count,
            })
            .collect(),
    })
}

fn design(row: designs::Row) -> F<DesignDoc> {
    let document = row.body_json.0;

    Ok(DesignDoc {
        id: row.id,
        room: row.room,
        system: document.system,
        doc_type: document.doc_type,
        name: document.name,
        group: document.group_name,
        values: document.values,
        body: document.body,
        provenance: document.provenance,
        tags: document.tags,
        authority: authority(&row.authority_state)?,
        superseded_by: row.superseded_by,
        created_at: Rfc3339Timestamp::from_utc(row.created_at).map_err(storage)?,
    })
}

async fn write_design(ctx: &Context<'_>, request: &DesignDocWrite) -> F<Reply> {
    let (id, change) = designs::write(ctx.pool, ctx.actor, request)
        .await
        .map_err(dispatch_context::akasha)?;
    ctx.record(change.as_slice()).await?;

    Ok(Reply::DesignDocWrite { id })
}

fn authority(state: &str) -> F<RecordAuthority> {
    RecordAuthority::parse(state).ok_or_else(|| storage("record authority"))
}
