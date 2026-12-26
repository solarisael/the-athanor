//! Keep vector reads in the ranking snapshot and retain only qualifying scores.
use crate::{Actor, Error};
use futures_util::TryStreamExt;
use sqlx::PgConnection;

#[derive(Default)]
pub struct Hits {
    pub ids: Vec<i64>,
    pub scores: Vec<f64>,
}

pub(super) async fn score(
    db: &mut PgConnection,
    actor: &Actor,
    model: &str,
    query: &[f32],
    minimum: f64,
) -> Result<Hits, Error> {
    let dimensions =
        i32::try_from(query.len()).map_err(|_| Error::Refused("invalid query dimensions"))?;
    let rows = sqlx::query_as::<_, (i64, Vec<f32>)>(
        "SELECT e.memory_id, e.embedding FROM akasha_embeddings e
         JOIN akasha_recallable($1,$2) v ON v.id=e.memory_id
         WHERE e.model=$3 AND cardinality(e.embedding)=$4 AND array_ndims(e.embedding)=1
           AND array_lower(e.embedding,1)=1
           AND CASE WHEN array_ndims(e.embedding)=1 THEN array_position(e.embedding,NULL) IS NULL ELSE false END",
    )
    .bind(actor.room.as_str())
    .bind(actor.operator.as_str())
    .bind(model)
    .bind(dimensions)
    .fetch(db);
    Ok(score_rows(rows, query, minimum).await?)
}

/// Stream only model- and dimension-matched rows from the caller's scope.
pub async fn score_rows(
    mut rows: impl futures_util::Stream<Item = Result<(i64, Vec<f32>), sqlx::Error>> + Unpin,
    query: &[f32],
    minimum: f64,
) -> Result<Hits, sqlx::Error> {
    let norm = query.iter().map(|&q| f64::from(q).powi(2)).sum::<f64>();
    let mut hits = Hits::default();
    while let Some((id, passage)) = rows.try_next().await? {
        let (mut dot, mut squared) = (0.0, 0.0);
        for (&q, p) in query.iter().zip(passage) {
            let p = f64::from(p);
            dot += f64::from(q) * p;
            squared += p * p;
        }
        // Zero norms and non-finite components yield a non-finite quotient.
        let similarity = dot / (norm * squared).sqrt();
        if similarity.is_finite() && similarity >= minimum {
            hits.ids.push(id);
            hits.scores.push(similarity);
        }
    }
    Ok(hits)
}
