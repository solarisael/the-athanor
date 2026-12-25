use super::trgm::QueryTrigrams;
use crate::{Actor, Error};
use futures_util::TryStreamExt;
use sqlx::{PgConnection, Row, postgres::PgRow};

/// None means exact SQL scoring without a prefilter. An empty shortlist is
/// different: only the trigram lane is excluded, not BM25F, date or cosine.
pub(super) async fn shortlist(
    db: &mut PgConnection,
    actor: &Actor,
    query: &str,
) -> Result<Option<Vec<i64>>, Error> {
    // For short probes the wire transfer costs more than scoring in PostgreSQL.
    if query.len() < 24 || !query.is_ascii() {
        return Ok(None);
    }

    let compatible: bool = sqlx::query_scalar(
        "SELECT datlocprovider = 'c' AND datctype IN ('C', 'POSIX', 'C.UTF-8', 'C.utf8')
         FROM pg_database WHERE datname = current_database()",
    )
    .fetch_one(&mut *db)
    .await?;

    if !compatible {
        return Ok(None);
    }

    let mut batches = sqlx::query("SELECT id,title,body FROM akasha_recallable($1,$2)")
        .bind(actor.room.as_str())
        .bind(actor.operator.as_str())
        .fetch(db)
        .try_chunks(128);
    let mut scan = Scan {
        filter: QueryTrigrams::new(query),
        ids: Vec::new(),
    };

    while let Some(rows) = batches.try_next().await.map_err(|err| err.1)? {
        scan = tokio::task::spawn_blocking(move || scan.filter_batch(rows))
            .await
            .map_err(|_| Error::Refused("recall content scan interrupted"))??;
    }

    Ok(Some(scan.ids))
}

struct Scan {
    filter: QueryTrigrams,
    ids: Vec<i64>,
}

impl Scan {
    fn filter_batch(mut self, rows: Vec<PgRow>) -> Result<Self, sqlx::Error> {
        for row in rows {
            if self.filter.candidate(row.try_get(1)?) || self.filter.candidate(row.try_get(2)?) {
                self.ids.push(row.try_get(0)?);
            }
        }

        Ok(self)
    }
}
