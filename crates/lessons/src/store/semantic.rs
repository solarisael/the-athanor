//! Rank visible passages in one snapshot. Never hold a connection across Ollama.
use super::{Family, Lesson};
use akasha::{
    EmbedClient, EmbeddingProvider,
    recall::{Hits, QueryVector, score_rows},
};
use hearth_ids::{RoomKey, Slug};
use sqlx::{PgConnection, PgPool, Postgres, Transaction};

fn passage(row: &Lesson) -> String {
    format!(
        "{}\n{}\n{}",
        row.title,
        row.rule.as_deref().unwrap_or_default(),
        row.body
    )
}

pub async fn embed(
    pool: &PgPool,
    client: &EmbedClient,
    row: &Lesson,
) -> Result<bool, akasha::Error> {
    let values = client.passage_values(&passage(row)).await?;
    store(pool, client, row, values).await
}

pub async fn embed_batch(
    pool: &PgPool,
    client: &EmbedClient,
    rows: &[Lesson],
) -> Result<usize, akasha::Error> {
    let vectors = client.passages(rows.iter().map(passage)).await?;
    let mut written = 0;
    for (row, values) in rows.iter().zip(vectors) {
        written += usize::from(store(pool, client, row, values).await?);
    }
    Ok(written)
}

/// Invalidation runs on content changes. Recheck the exact passage under a row
/// lock so an older, slower request cannot resurrect a stale vector.
async fn store(
    pool: &PgPool,
    client: &EmbedClient,
    row: &Lesson,
    values: Vec<f32>,
) -> Result<bool, akasha::Error> {
    let stored = sqlx::query(
        "WITH current_lesson AS (
             SELECT id FROM lessons WHERE id=$1 AND authority_state='active'
               AND title=$2 AND rule IS NOT DISTINCT FROM $3 AND body=$4 FOR SHARE
         ) INSERT INTO lesson_embeddings(lesson_id, model, embedding)
           SELECT id,$5,$6 FROM current_lesson
           ON CONFLICT (lesson_id) DO UPDATE SET model=EXCLUDED.model,
             embedding=EXCLUDED.embedding, updated_at=clock_timestamp()",
    )
    .bind(row.id)
    .bind(&row.title)
    .bind(&row.rule)
    .bind(&row.body)
    .bind(client.model().as_str())
    .bind(values)
    .execute(pool)
    .await?;
    Ok(stored.rows_affected() == 1)
}

pub(super) async fn snapshot(pool: &PgPool) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

pub(super) async fn scores(
    db: &mut PgConnection,
    room: &RoomKey,
    project: Option<&Slug>,
    family: Option<Family>,
    vector: &QueryVector<'_>,
    minimum: f64,
) -> Result<Hits, sqlx::Error> {
    let rows = sqlx::query_as(
        "SELECT l.id, e.embedding FROM lessons l JOIN lesson_embeddings e ON e.lesson_id=l.id
         WHERE l.scope IN ('house',$1) AND l.authority_state='active'
           AND CASE WHEN $2::text IS NULL THEN l.project IS NULL OR l.project=$3
                    ELSE l.family=$2 AND ($3::text IS NULL OR l.project=$3) END
           AND e.model=$4 AND e.dimensions=$5 AND array_lower(e.embedding,1)=1
           AND CASE WHEN array_ndims(e.embedding)=1 THEN array_position(e.embedding,NULL) IS NULL ELSE false END",
    )
    .bind(room.as_str()).bind(family).bind(project.map(Slug::as_str))
    .bind(vector.model()).bind(vector.values().len() as i32).fetch(db);
    score_rows(rows, vector.values(), minimum).await
}

/// Task cards never fetch bodies, even for an imported lesson with no rule.
pub async fn cards(
    pool: &PgPool,
    room: &RoomKey,
    project: Option<&Slug>,
    vector: &QueryVector<'_>,
) -> Result<Vec<(i64, String, Option<String>)>, sqlx::Error> {
    let mut tx = snapshot(pool).await?;
    let hits = scores(&mut tx, room, project, None, vector, 0.30).await?;
    let rows = sqlx::query_as(
        "SELECT l.id, left(l.title, 240), l.rule FROM lessons l
         JOIN unnest($1::bigint[], $2::float8[]) AS hit(id, score) USING(id)
         ORDER BY hit.score DESC, l.id LIMIT 3",
    )
    .bind(hits.ids)
    .bind(hits.scores)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(rows)
}
