use crate::{Error, fence};
use akasha::Actor;
use hearth_ids::CommonsOrRoomKey;
use presence::anamnesis::{Activation, Drawer, Fidelity, Kind, Repetition, Write, WritePlan};
use serde_json::json;
use sqlx::{PgConnection, PgPool};

/// Optional drawer text that the plan does not need to judge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Notes<'a> {
    pub shape: Option<&'a str>,
    pub counsel: Option<&'a str>,
    pub peak: Option<&'a str>,
    pub beginning: Option<&'a str>,
    pub canon_links: &'a [&'a str],
    pub tags: &'a [&'a str],
    pub dormant: bool,
}

#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct Receipt {
    pub id: i64,
    pub title: String,
    pub kind: String,
    #[sqlx(skip)]
    pub rep_number: Option<i32>,
}

/// Shelve a drawer, or append a lived repetition to a cycle.
///
/// Adding a title again rewords that drawer. Repeating a repetition verbatim is a
/// retry; the same number with different words is refused.
pub async fn write(
    pool: &PgPool,
    actor: &Actor,
    plan: &WritePlan<'_>,
    notes: &Notes<'_>,
) -> Result<Receipt, Error> {
    plan.validate().map_err(Error::Refused)?;
    let room = match plan.owner {
        CommonsOrRoomKey::Commons => None,
        CommonsOrRoomKey::Room(room) if *room == actor.room => Some(room.as_str()),
        CommonsOrRoomKey::Room(_) => {
            return Err(Error::Refused("the drawer belongs to another room"));
        }
    };

    let mut tx = pool.begin().await?;
    fence(&mut tx, actor).await?;

    let receipt = match &plan.operation {
        Write::Add(drawer) => add(&mut tx, room, plan, drawer, notes).await?,
        Write::Append(rep) => {
            if *notes != Notes::default() {
                return Err(Error::Refused("a repetition cannot reword its drawer"));
            }
            append(&mut tx, room, plan, rep).await?
        }
    };

    tx.commit().await?;
    Ok(receipt)
}

async fn add(
    db: &mut PgConnection,
    room: Option<&str>,
    plan: &WritePlan<'_>,
    drawer: &Drawer<'_>,
    notes: &Notes<'_>,
) -> Result<Receipt, Error> {
    // Keys are column names, so values match by name and never by position.
    let row = json!({
        "room": room,
        "kind": match drawer.kind {
            Kind::Pillar => "pillar",
            Kind::Cycle => "cycle",
        },
        "fidelity": match drawer.fidelity {
            Fidelity::Record => "record",
            Fidelity::RawMaterial => "raw-material",
        },
        "activation": match drawer.activation {
            Activation::Wake => "wake",
            Activation::Fork => "fork",
        },
        "active": !notes.dormant,
        "title": plan.title.trim(),
        "shape": notes.shape,
        "peak": notes.peak,
        "beginning": notes.beginning,
        "ramp": drawer.ramp,
        "counsel": notes.counsel,
        "verify_note": drawer.verify_note,
        "source_paths": plan.source_paths,
        "canon_links": notes.canon_links,
        "tags": notes.tags,
    });

    // A cycle turned pillar would strand its repetitions, so a clash of kinds matches no row.
    let mut receipt: Receipt = sqlx::query_as(
        "INSERT INTO anamnesis (room, kind, fidelity, activation, active, title, shape, peak,
             beginning, ramp, counsel, verify_note, source_paths, canon_links, tags)
         SELECT room, kind, fidelity, activation, active, title, shape, peak,
             beginning, ramp, counsel, verify_note, source_paths, canon_links, tags
         FROM jsonb_populate_record(NULL::anamnesis, $1)
         ON CONFLICT (room, title) DO UPDATE SET
             fidelity = excluded.fidelity, activation = excluded.activation,
             active = excluded.active, shape = excluded.shape, peak = excluded.peak,
             beginning = excluded.beginning, ramp = excluded.ramp, counsel = excluded.counsel,
             verify_note = excluded.verify_note, source_paths = excluded.source_paths,
             canon_links = excluded.canon_links, tags = excluded.tags, updated_at = now()
         WHERE anamnesis.kind = excluded.kind
         RETURNING id, title, kind",
    )
    .bind(row)
    .fetch_optional(&mut *db)
    .await?
    .ok_or(Error::Refused("a drawer cannot change its kind"))?;

    if let Some(seed) = drawer.seed {
        receipt.rep_number = Some(record(db, receipt.id, seed, None).await?);
    }

    Ok(receipt)
}

async fn append(
    db: &mut PgConnection,
    room: Option<&str>,
    plan: &WritePlan<'_>,
    rep: &Repetition,
) -> Result<Receipt, Error> {
    let source = match plan.source_paths {
        [] => None,
        [path] => Some(*path),
        _ => return Err(Error::Refused("a repetition has one source path")),
    };

    let mut receipt: Receipt = sqlx::query_as(
        "SELECT id, title, kind FROM anamnesis
         WHERE room IS NOT DISTINCT FROM $1 AND title = $2 AND kind = 'cycle' FOR UPDATE",
    )
    .bind(room)
    .bind(plan.title.trim())
    .fetch_optional(&mut *db)
    .await?
    .ok_or(Error::NoCycle)?;

    receipt.rep_number = Some(record(db, receipt.id, rep, source).await?);
    Ok(receipt)
}

/// The caller holds the drawer's row lock, so equal numbers arrive one at a time.
async fn record(
    db: &mut PgConnection,
    cabinet_id: i64,
    rep: &Repetition,
    source_path: Option<&str>,
) -> Result<i32, Error> {
    let number = i32::try_from(rep.number.get())
        .map_err(|_| Error::Refused("the repetition number is too large"))?;
    let row = json!({
        "cabinet_id": cabinet_id,
        "rep_number": number,
        "occurred_on": rep.occurred_on.map(|date| date.as_naive()),
        "how_it_went": rep.how_it_went.as_str(),
        "portal_pull": rep.portal_pull.as_str(),
        "lighter": rep.lighter.as_str(),
        "source_path": source_path,
    });

    let recorded: bool = sqlx::query_scalar(
        "WITH lived AS (
             SELECT * FROM jsonb_populate_record(NULL::anamnesis_reps, $1)
         ), added AS (
             INSERT INTO anamnesis_reps (cabinet_id, rep_number, occurred_on, how_it_went,
                 portal_pull, lighter, source_path)
             SELECT cabinet_id, rep_number, occurred_on, how_it_went,
                 portal_pull, lighter, source_path FROM lived
             ON CONFLICT (cabinet_id, rep_number) DO NOTHING RETURNING id
         )
         SELECT EXISTS (SELECT FROM added) OR EXISTS (
             SELECT FROM anamnesis_reps kept JOIN lived USING (cabinet_id, rep_number)
             WHERE (kept.occurred_on, kept.how_it_went, kept.portal_pull, kept.lighter,
                    kept.source_path)
                 IS NOT DISTINCT FROM
                   (lived.occurred_on, lived.how_it_went, lived.portal_pull, lived.lighter,
                    lived.source_path))",
    )
    .bind(row)
    .fetch_one(db)
    .await?;

    if !recorded {
        return Err(Error::Refused(
            "that repetition is already recorded with different words",
        ));
    }

    Ok(number)
}
