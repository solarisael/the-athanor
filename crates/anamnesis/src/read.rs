use crate::{Error, fence};
use akasha::Actor;
use presence::anamnesis::{Read, ReadMode};
use serde::Deserialize;
use sqlx::{PgConnection, PgPool, types::Json};

/// `room` is `None` for a commons drawer.
#[derive(Debug, sqlx::FromRow)]
pub struct Drawer {
    // Count matches in the same snapshot as the ranked rows, before LIMIT.
    matching: i64,
    pub id: i64,
    pub room: Option<String>,
    pub kind: String,
    pub fidelity: String,
    pub activation: String,
    pub active: bool,
    pub title: String,
    pub shape: Option<String>,
    pub peak: Option<String>,
    pub beginning: Option<String>,
    pub ramp: String,
    pub counsel: Option<String>,
    pub verify_note: Option<String>,
    pub source_paths: Vec<String>,
    pub canon_links: Vec<String>,
    pub tags: Vec<String>,
    /// The newest three, told oldest first.
    pub reps: Json<Vec<Rep>>,
}

#[derive(Debug, Deserialize)]
pub struct Rep {
    pub rep_number: i32,
    pub occurred_on: Option<chrono::NaiveDate>,
    pub how_it_went: String,
    pub portal_pull: String,
    pub lighter: String,
    pub source_path: Option<String>,
}

#[derive(Debug)]
pub struct Shelf {
    pub drawers: Vec<Drawer>,
    /// Wake cycles withheld because a blank verify note leaves nothing to check against.
    pub unverifiable: Vec<i64>,
    pub unverifiable_count: i64,
}

impl Shelf {
    /// The read limit is positive, so an empty page always means zero matches.
    pub fn matching(&self) -> i64 {
        self.drawers.first().map_or(0, |drawer| drawer.matching)
    }
}

const COLUMNS: &str = "
    count(*) OVER () AS matching, id, room, kind, fidelity, activation, active, title, shape, peak, beginning,
    ramp, counsel, verify_note, source_paths, canon_links, tags,
    (SELECT coalesce(jsonb_agg(to_jsonb(rep) ORDER BY occurred_on NULLS FIRST, rep_number), '[]')
     FROM (SELECT rep_number, occurred_on, how_it_went, portal_pull, lighter, source_path
           FROM anamnesis_reps WHERE cabinet_id = drawer.id
           ORDER BY occurred_on DESC NULLS LAST, rep_number DESC LIMIT 3) rep) AS reps";

/// Read the actor's own drawers and the commons.
pub async fn read(pool: &PgPool, actor: &Actor, request: &Read<'_>) -> Result<Shelf, Error> {
    if *request.room != actor.room {
        return Err(Error::Refused("the Cabinet read names another room"));
    }

    let mut tx = pool.begin().await?;
    fence(&mut tx, actor).await?;

    let limit = i64::from(request.limit.get());
    // Read::new guarantees that only a wake can arrive without a query.
    let shelf = match (request.mode(), request.query()) {
        (ReadMode::Consult, Some(query)) => Shelf {
            drawers: consult(&mut tx, actor, query, limit).await?,
            unverifiable: Vec::new(),
            unverifiable_count: 0,
        },
        _ => wake(&mut tx, actor, limit).await?,
    };

    tx.commit().await?;
    Ok(shelf)
}

async fn wake(db: &mut PgConnection, actor: &Actor, limit: i64) -> Result<Shelf, Error> {
    let sql = format!(
        r"SELECT {COLUMNS} FROM anamnesis drawer
          WHERE (room = $1 OR room IS NULL) AND activation = 'wake'
            AND (kind = 'pillar' OR (active AND coalesce(verify_note, '') ~ '\S'))
          ORDER BY kind = 'pillar' DESC, updated_at DESC, id DESC
          LIMIT $2"
    );
    let drawers = sqlx::query_as(&sql)
        .bind(actor.room.as_str())
        .bind(limit)
        .fetch_all(&mut *db)
        .await?;

    let withheld = sqlx::query_as::<_, (i64, i64)>(
        r"SELECT id, count(*) OVER () FROM anamnesis
          WHERE (room = $1 OR room IS NULL) AND activation = 'wake'
            AND kind = 'cycle' AND active AND coalesce(verify_note, '') !~ '\S'
          ORDER BY updated_at DESC, id DESC
          LIMIT $2",
    )
    .bind(actor.room.as_str())
    .bind(limit)
    .fetch_all(db)
    .await?;

    Ok(Shelf {
        drawers,
        unverifiable_count: withheld.first().map_or(0, |row| row.1),
        unverifiable: withheld.into_iter().map(|row| row.0).collect(),
    })
}

async fn consult(
    db: &mut PgConnection,
    actor: &Actor,
    query: &str,
    limit: i64,
) -> Result<Vec<Drawer>, Error> {
    // The Cabinet has always been stemmed as Portuguese. Substring matches carry the rest.
    // enough: vectors are computed per read; index them when a room holds thousands of drawers.
    let sql = format!(
        "SELECT {COLUMNS} FROM anamnesis drawer
         CROSS JOIN LATERAL (SELECT lower(concat_ws(' ', title, shape, ramp, counsel, peak,
             array_to_string(canon_links, ' '), array_to_string(tags, ' '))) AS haystack) joined
         CROSS JOIN LATERAL (SELECT to_tsvector('portuguese', haystack) AS words,
             plainto_tsquery('portuguese', $2) AS wanted) search
         WHERE (room = $1 OR room IS NULL)
           AND (words @@ wanted OR strpos(haystack, lower($2)) > 0)
         ORDER BY ts_rank_cd(words, wanted) * 10 + similarity(haystack, lower($2)) DESC,
             updated_at DESC, id DESC
         LIMIT $3"
    );

    Ok(sqlx::query_as(&sql)
        .bind(actor.room.as_str())
        .bind(query)
        .bind(limit)
        .fetch_all(db)
        .await?)
}
