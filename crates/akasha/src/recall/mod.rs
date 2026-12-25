//! Scope-filtered lexical and semantic retrieval. Ranking does not confer authority.
mod cosine;
mod embedding;
mod profile;

pub use embedding::{EmbedClient, Embedding};
pub use profile::RankingProfile;

use crate::{Actor, EmbeddingProvider, Error};
use hearth_ids::UnitFraction;
use protocol::commands::memory::RecallQuery;
use serde::Serialize;
use sqlx::PgPool;

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct MemoryMatch {
    pub id: i64,
    pub title: String,
    pub excerpt: String,
    pub kind: String,
    pub event_date: Option<chrono::NaiveDate>,
    pub amendments: Vec<String>,
    pub bm25f_score: f64,
    pub lexical_score: f64,
    pub semantic_score: Option<f64>,
    pub score: f64,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct CanonMatch {
    pub id: i64,
    pub term_key: String,
    pub entity_type: String,
    pub summary: String,
}

#[derive(Debug, Serialize)]
pub struct Recall {
    pub memories: Vec<MemoryMatch>,
    pub canon: Vec<CanonMatch>,
}

/// Query PostgreSQL without contacting an embedding provider.
pub async fn search(
    pool: &PgPool,
    actor: &Actor,
    request: &RecallQuery,
    profile: RankingProfile,
) -> Result<Recall, Error> {
    find(pool, actor, request, profile, None).await
}

/// Embed the query once before acquiring a database connection. Provider failures
/// are returned, so a caller choosing lexical-only degradation can disclose it.
pub async fn search_semantic(
    pool: &PgPool,
    actor: &Actor,
    request: &RecallQuery,
    profile: RankingProfile,
    provider: &impl EmbeddingProvider,
    minimum_similarity: UnitFraction,
) -> Result<Recall, Error> {
    let vector = provider.embed(&request.query).await?;
    let model = provider.model().as_str();

    if !embedding::usable_vector(&vector) {
        return Err(Error::Refused("invalid query embedding"));
    }

    find(
        pool,
        actor,
        request,
        profile,
        Some((model, &vector, minimum_similarity.get())),
    )
    .await
}

async fn find(
    pool: &PgPool,
    actor: &Actor,
    request: &RecallQuery,
    profile: RankingProfile,
    semantic: Option<(&str, &[f32], f64)>,
) -> Result<Recall, Error> {
    let limit = i64::from(request.limit.map_or(12, |limit| limit.get().min(100)));
    let query = request.query.as_str();
    let bias = profile.bias();
    let room = actor.room.as_str();
    let operator = actor.operator.as_str();

    // Memories and canon must see the same authority snapshot.
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;

    sqlx::query("SET LOCAL pg_trgm.word_similarity_threshold = 0.30")
        .execute(&mut *tx)
        .await?;

    let hits = match semantic {
        Some((model, vector, minimum)) => {
            cosine::score(&mut tx, actor, model, vector, minimum).await?
        }
        None => cosine::Hits::default(),
    };
    let memories = sqlx::query_as(include_str!("memories.sql"))
        .bind(room)
        .bind(operator)
        .bind(query)
        .bind(limit)
        .bind(&hits.ids)
        .bind(&hits.scores)
        .bind(bias.memory_kinds)
        .bind(bias.recency)
        .bind(semantic.map(|(_, _, minimum)| minimum))
        .fetch_all(&mut *tx)
        .await?;
    let canon = sqlx::query_as(include_str!("canon.sql"))
        .bind(room)
        .bind(operator)
        .bind(query)
        .bind(limit)
        .bind(bias.canon_kinds)
        .fetch_all(&mut *tx)
        .await?;
    tx.commit().await?;

    Ok(Recall { memories, canon })
}
