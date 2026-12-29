use anamnesis::{Error, Notes};
use dispatch_context::{Context, inactive_spirit, refuse, sql, storage};
use hearth_ids::{CommonsOrRoomKey, NonEmptyText};
use presence::anamnesis as plan;
use protocol::{
    CommandMeta, Failure, FailureClass, ServerEnvelope, ServerResponse,
    commands::continuity::{
        AnamnesisActivation as Activation, AnamnesisAppend, AnamnesisDrawer, AnamnesisEntry,
        AnamnesisEntryRep, AnamnesisFidelity as Fidelity, AnamnesisKind as Kind,
        AnamnesisMode as Mode, AnamnesisRep, AnamnesisWrite, Reply,
    },
};
use std::{
    io,
    num::{NonZeroU16, NonZeroU32},
};

use crate::{date, id};

const DEFAULT_LIMIT: u32 = 10;
const WAKE_BYTES: usize = 8 * 1024;

pub(crate) async fn read(
    ctx: &Context<'_>,
    mode: Mode,
    query: Option<&NonEmptyText<512>>,
    limit: Option<NonZeroU16>,
) -> Result<Reply, Failure> {
    let mode = match mode {
        Mode::Wake => plan::ReadMode::Wake,
        Mode::Consult => plan::ReadMode::Consult,
    };
    let limit = limit.map_or(DEFAULT_LIMIT, |limit| u32::from(limit.get()));
    let request = plan::Read::new(
        &ctx.actor.room,
        mode,
        query.map(NonEmptyText::as_str),
        limit,
    )
    .map_err(|reason| refuse(FailureClass::InvalidInput, "invalid_counsel", reason))?;

    let shelf = anamnesis::read(ctx.pool, ctx.actor, &request)
        .await
        .map_err(failure)?;

    page(&ctx.frame.meta, shelf, mode == plan::ReadMode::Wake)
}

// Measure escaped JSON, not source characters. Keep the ranked prefix: a
// repetition, verification note or source path must never be cut off.
fn page(meta: &CommandMeta, shelf: anamnesis::Shelf, wake: bool) -> Result<Reply, Failure> {
    let mut omitted_drawers = usize::try_from(shelf.matching()).map_err(storage)?;
    let mut omitted_unverifiable = usize::try_from(shelf.unverifiable_count).map_err(storage)?;

    let mut entries = Vec::new();
    let mut unverifiable = Vec::new();
    let mut size = Bytes(0);

    if wake {
        let empty = Reply::AnamnesisRead {
            entries: Vec::new(),
            unverifiable: Vec::new(),
            omitted_drawers,
            omitted_unverifiable,
        };
        let frame = ServerEnvelope::response(meta, ServerResponse::Continuity(empty));
        serde_json::to_writer(&mut size, &frame).map_err(storage)?;
    }

    for drawer in shelf.drawers {
        let row = entry(drawer)?;
        if wake && !size.admit(&row, entries.is_empty(), omitted_drawers)? {
            break;
        }
        entries.push(row);
        omitted_drawers -= 1;
    }

    for raw in shelf.unverifiable {
        let warning = id(raw)?;
        if !size.admit(&warning, unverifiable.is_empty(), omitted_unverifiable)? {
            break;
        }
        unverifiable.push(warning);
        omitted_unverifiable -= 1;
    }

    Ok(Reply::AnamnesisRead {
        entries,
        unverifiable,
        omitted_drawers,
        omitted_unverifiable,
    })
}

struct Bytes(usize);

impl Bytes {
    fn admit(
        &mut self,
        row: &impl serde::Serialize,
        first: bool,
        omitted: usize,
    ) -> Result<bool, Failure> {
        let mut next = Self(self.0 + usize::from(!first));
        serde_json::to_writer(&mut next, row).map_err(storage)?;

        // The count loses a digit at 10 -> 9, 100 -> 99, etc.
        if omitted.ilog10() > (omitted - 1).max(1).ilog10() {
            next.0 -= 1;
        }
        if next.0 > WAKE_BYTES {
            return Ok(false);
        }

        *self = next;
        Ok(true)
    }
}

impl io::Write for Bytes {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) async fn write(ctx: &Context<'_>, write: &AnamnesisWrite) -> Result<Reply, Failure> {
    let receipt = match write {
        AnamnesisWrite::Add(drawer) => add(ctx, drawer).await,
        AnamnesisWrite::AppendRep(append) => append_rep(ctx, append).await,
    }
    .map_err(failure)?;

    Ok(Reply::AnamnesisWrite {
        drawer_id: id(receipt.id)?,
        title: receipt.title,
        rep_number: receipt.rep_number.map(rep_number).transpose()?,
    })
}

async fn add(ctx: &Context<'_>, drawer: &AnamnesisDrawer) -> Result<anamnesis::Receipt, Error> {
    let seed = drawer.seed_rep.as_ref().map(repetition);
    let sources = texts(&drawer.source_paths);
    let canon = texts(&drawer.canon);
    let tags = texts(&drawer.tags);

    let request = plan::WritePlan {
        owner: &CommonsOrRoomKey::Room(ctx.actor.room.clone()),
        title: drawer.title.as_str(),
        source_paths: &sources,
        operation: plan::Write::Add(plan::Drawer {
            kind: match drawer.kind {
                Kind::Pillar => plan::Kind::Pillar,
                Kind::Cycle => plan::Kind::Cycle,
            },
            activation: match drawer.activation {
                Activation::Wake => plan::Activation::Wake,
                Activation::Fork => plan::Activation::Fork,
            },
            fidelity: match drawer.fidelity {
                Fidelity::Record => plan::Fidelity::Record,
                Fidelity::RawMaterial => plan::Fidelity::RawMaterial,
            },
            ramp: drawer.ramp.as_str(),
            verify_note: text(&drawer.verify_note),
            seed: seed.as_ref(),
            allow_empty_cycle: drawer.allow_empty_cycle,
        }),
    };
    let notes = Notes {
        shape: text(&drawer.shape),
        counsel: text(&drawer.counsel),
        peak: text(&drawer.peak),
        beginning: text(&drawer.beginning),
        canon_links: &canon,
        tags: &tags,
        dormant: drawer.dormant,
    };

    anamnesis::write(ctx.pool, ctx.actor, &request, &notes).await
}

async fn append_rep(
    ctx: &Context<'_>,
    append: &AnamnesisAppend,
) -> Result<anamnesis::Receipt, Error> {
    let rep = repetition(&append.rep);
    let sources = texts(&append.source_paths);
    let request = plan::WritePlan {
        owner: &CommonsOrRoomKey::Room(ctx.actor.room.clone()),
        title: append.title.as_str(),
        source_paths: &sources,
        operation: plan::Write::Append(&rep),
    };

    anamnesis::write(ctx.pool, ctx.actor, &request, &Notes::default()).await
}

fn repetition(rep: &AnamnesisRep) -> plan::Repetition {
    plan::Repetition {
        number: rep.number,
        occurred_on: rep.occurred_on,
        how_it_went: rep.how_it_went.clone(),
        portal_pull: rep.portal_pull.clone(),
        lighter: rep.lighter.clone(),
    }
}

fn text<const MAX: usize>(value: &Option<NonEmptyText<MAX>>) -> Option<&str> {
    value.as_ref().map(NonEmptyText::as_str)
}

fn texts<const MAX: usize>(values: &[NonEmptyText<MAX>]) -> Vec<&str> {
    values.iter().map(NonEmptyText::as_str).collect()
}

fn entry(drawer: anamnesis::Drawer) -> Result<AnamnesisEntry, Failure> {
    let kind = match drawer.kind.as_str() {
        "pillar" => Kind::Pillar,
        "cycle" => Kind::Cycle,
        _ => return Err(storage("unknown drawer kind")),
    };
    let fidelity = match drawer.fidelity.as_str() {
        "record" => Fidelity::Record,
        "raw-material" => Fidelity::RawMaterial,
        _ => return Err(storage("unknown drawer fidelity")),
    };
    let activation = match drawer.activation.as_str() {
        "wake" => Activation::Wake,
        "fork" => Activation::Fork,
        _ => return Err(storage("unknown drawer activation")),
    };
    let owner = drawer
        .room
        .map_or(Ok(CommonsOrRoomKey::Commons), CommonsOrRoomKey::parse)
        .map_err(storage)?;

    Ok(AnamnesisEntry {
        id: id(drawer.id)?,
        owner,
        kind,
        fidelity,
        activation,
        active: drawer.active,
        title: drawer.title,
        ramp: drawer.ramp,
        shape: drawer.shape,
        counsel: drawer.counsel,
        peak: drawer.peak,
        beginning: drawer.beginning,
        verify_note: drawer.verify_note,
        canon: drawer.canon_links,
        source_paths: drawer.source_paths,
        tags: drawer.tags,
        reps: drawer
            .reps
            .0
            .into_iter()
            .map(entry_rep)
            .collect::<Result<_, _>>()?,
    })
}

fn entry_rep(rep: anamnesis::Rep) -> Result<AnamnesisEntryRep, Failure> {
    Ok(AnamnesisEntryRep {
        number: rep_number(rep.rep_number)?,
        occurred_on: date(rep.occurred_on)?,
        how_it_went: rep.how_it_went,
        portal_pull: rep.portal_pull,
        lighter: rep.lighter,
        source_path: rep.source_path,
    })
}

fn rep_number(raw: i32) -> Result<NonZeroU32, Failure> {
    u32::try_from(raw)
        .and_then(NonZeroU32::try_from)
        .map_err(storage)
}

fn failure(error: Error) -> Failure {
    match error {
        Error::Inactive => inactive_spirit(),
        Error::NoCycle => refuse(
            FailureClass::NotFound,
            "cycle_absent",
            "No cycle with this title exists in the room",
        ),
        Error::Refused(reason) => refuse(FailureClass::InvalidInput, "cabinet_refused", reason),
        Error::Sql(error) => sql(error),
    }
}
