//! Rank visible passages in one snapshot. Never hold a connection across Ollama.
use super::{Family, Lesson};
use akasha::{
    EmbedClient, EmbeddingProvider,
    recall::{Hits, QueryVector, score_rows},
};
use hearth_ids::{RoomKey, Slug};
use protocol::commands::PrepareContext;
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

#[derive(sqlx::FromRow)]
pub struct TurnLesson {
    pub id: i64,
    pub title: String,
    pub rule: Option<String>,
    pub body: Option<String>,
    pub first_in_group: bool,
}

/// The caller holds a repeatable-read snapshot. Only familiar requests receive bodies.
/// A primary turn keeps the calibrated semantic ranking when it has hits.
pub async fn turn_lessons(
    db: &mut PgConnection,
    room: &RoomKey,
    request: &PrepareContext,
    vector: Option<&QueryVector<'_>>,
) -> Result<Vec<TurnLesson>, sqlx::Error> {
    let project = request.project.as_ref();
    let hits = match vector {
        Some(v) => scores(db, room, project, None, v, 0.30).await?,
        None => Hits::default(),
    };

    // Natural prompts aren't search expressions: match any stem, not every filler word.
    // One row per lesson, even when both retrieval methods and a shared tag agree.
    sqlx::query_as(
        "WITH prompt AS (
             SELECT websearch_to_tsquery('english',
                 regexp_replace($3, '[^[:alnum:]]+', ' OR ', 'g')) AS wanted
         ), ranked AS (
             SELECT l.id,
                    CASE WHEN NOT $4 THEN 0
                         WHEN l.family='project' THEN 1
                         WHEN l.trigger_spec->'tags' ? 'familiar-role:shared' THEN 0
                         ELSE 2 END AS lane,
                    coalesce(hit.score, 0) +
                    CASE WHEN $4 OR cardinality($5)=0 THEN ts_rank(
                        setweight(to_tsvector('english', concat_ws(' ', l.title, l.rule,
                            l.slug, l.trigger_spec->>'tags')), 'A') ||
                        to_tsvector('english', l.body), prompt.wanted)
                    ELSE 0 END AS score
             FROM lessons l LEFT JOIN unnest($5::bigint[], $6::float8[]) AS hit(id, score) USING(id)
             CROSS JOIN prompt
             WHERE l.scope IN ('house',$1) AND l.authority_state='active'
               AND (l.project=$2 OR (l.family<>'project' AND l.project IS NULL))
               AND (NOT $4 OR l.family IN ('coding','project'))
         ), selected AS (
             SELECT id, lane, row_number() OVER (PARTITION BY lane ORDER BY score DESC, id) AS slot
             FROM ranked WHERE score > 0 OR ($4 AND lane IN (0,1))
             ORDER BY slot, lane LIMIT CASE WHEN $4 THEN 48 ELSE 3 END
         )
         SELECT l.id, left(l.title,240) AS title, l.rule,
                CASE WHEN $4 AND octet_length(l.body) <= $7 THEN l.body END AS body,
                slot=1 AS first_in_group
         FROM selected JOIN lessons l USING(id) ORDER BY slot, lane",
    )
    .bind(room.as_str())
    .bind(project.map(Slug::as_str))
    .bind(request.query.as_str())
    .bind(request.familiar.is_some())
    .bind(hits.ids)
    .bind(hits.scores)
    .bind(i32::from(request.max_bytes.get()))
    .fetch_all(db)
    .await
}
