mod bm25f_candidates;
mod content_lane;
mod embedding;
mod evidence;
mod memory_reference;
mod pointer_files;
mod profile;
pub(crate) mod scope;
mod semantic;
mod semantic_vocabulary;
mod temporal;
mod thread_neighbors;
mod trgm;

pub use content_lane::explain_content_lane_for_test;
pub use semantic_vocabulary::refresh_semantic_vocabulary;

use crate::bm25f;
use crate::cluster::{cluster_resonance, cluster_staleness};
use crate::config::{AppError, Config, EMBED_DIMENSION, EmbeddingMode, HTTP_CLIENT};
use crate::insula::OutcomeClass;
use crate::insula_writer::{EmitterSpan, end_span};
use crate::settings::RoomSettings;
use bm25f_candidates::{load_bm25f_candidates_for_terms, load_bm25f_candidates_for_terms_broad};
use chrono::{NaiveDate, Utc};
use content_lane::content_lane_rows;
use embedding::{EmbedError, embed_query};
use evidence::{
    bounded_excerpt, build_rerank_candidates, candidate_terms, exceeds_excerpt, like_patterns,
    lookup_terms, query_dates, query_terms, should_build_rerank_candidates, source_passage,
};
use hearth::RecallRequest;
use memory_reference::{
    apply_manual_record_cap, hydrate_record_bodies, memory_references, resolve_memory_references,
};
use pointer_files::protocol_pointer_files;
use profile::{CanonOrder, apply_and_order, for_mode};
use scope::ScopeFilter;
use semantic::{SEMANTIC_ORIGINAL_EVIDENCE, SemanticLane, vector_literal};
use semantic_vocabulary::{load_semantic_vocabulary_concepts, semantic_vocabulary_terms};
use serde::Serialize;
use sqlx::{PgPool, Row};
use std::collections::{BTreeMap, BTreeSet};
use temporal::{compare_weighted_lane, memory_temporal_factor, weighted_lane_score};
use thread_neighbors::attach_memory_links;

#[derive(Debug, Serialize)]
pub struct RecallResult {
    pub ok: bool,
    pub query: String,
    pub found: bool,
    pub source: &'static str,
    /// `auto` or `manual`: which projection shaped `retrievalCandidates`.
    pub projection: &'static str,
    /// The ranking mode this recall resolved to. Echoed even while the profile
    /// gate is off, so telemetry can split on it.
    pub mode: &'static str,
    pub warnings: Vec<String>,
    #[serde(rename = "retrievalCandidates")]
    pub retrieval_candidates: Vec<serde_json::Value>,
    #[serde(rename = "canonMatches")]
    pub canon_matches: Vec<serde_json::Value>,
    #[serde(rename = "semanticChunks")]
    pub semantic_chunks: Vec<serde_json::Value>,
    #[serde(rename = "contentChunks")]
    pub content_chunks: Vec<serde_json::Value>,
    #[serde(rename = "dateMatches")]
    pub date_matches: Vec<serde_json::Value>,
    #[serde(rename = "queryDates")]
    pub query_dates: Vec<serde_json::Value>,
    pub taxonomy: serde_json::Value,
    #[serde(rename = "clusterStaleness", skip_serializing_if = "Option::is_none")]
    pub cluster_staleness: Option<serde_json::Value>,
    #[serde(rename = "clusterResonance", skip_serializing_if = "Option::is_none")]
    pub cluster_resonance: Option<serde_json::Value>,
    #[serde(rename = "rerankCandidates", skip_serializing_if = "Option::is_none")]
    pub rerank_candidates: Option<Vec<serde_json::Value>>,
}

/// One phase of a recall, observed as a child of the request's `recall`
/// span. An unfinished phase dropped by an early `?` exit ends as an error;
/// the parent span carries the exact error class.
struct Phase(Option<EmitterSpan>);

impl Phase {
    fn start(parent: Option<&EmitterSpan>, operation: &'static str) -> Self {
        Self(parent.and_then(|span| span.child(operation)))
    }

    fn bytes_in(&mut self, bytes: usize) {
        if let Some(span) = &mut self.0 {
            span.set_bytes_in(bytes);
        }
    }

    fn ok(mut self) {
        end_span(self.0.take(), OutcomeClass::Ok, None);
    }

    fn degraded(mut self, class: &'static str) {
        end_span(self.0.take(), OutcomeClass::Degraded, Some(class));
    }
}

impl Drop for Phase {
    fn drop(&mut self) {
        end_span(
            self.0.take(),
            OutcomeClass::Error,
            Some("recall.phase_aborted"),
        );
    }
}

pub async fn recall(
    pool: &PgPool,
    cfg: &Config,
    request: RecallRequest,
    span: Option<&EmitterSpan>,
) -> Result<RecallResult, AppError> {
    let room = request.room().as_str();
    let query = request.query();
    let temporal_decay = request.temporal_decay();
    let projection = request.projection();
    let mode = request.mode();
    let semantic_top_k = request.semantic_top_k();
    let content_top_k = request.content_top_k();
    let semantic_min_similarity = request.semantic_min_similarity();
    let content_min_similarity = request.content_min_similarity();
    let manual_limit = i64::from(semantic_top_k.max(content_top_k));
    let lexical_limit = if projection.is_manual() {
        manual_limit as usize
    } else {
        8
    };
    let phase = Phase::start(span, "recall.settings");
    let settings = RoomSettings::load(pool, room).await?;
    let profile = for_mode(mode, settings.recall_mode_profiles_enabled);
    let rooms = vec![room.to_owned(), "house".to_owned()];
    let mut warnings = Vec::new();
    let scope = ScopeFilter::load(
        pool,
        request.operator().map(|operator| operator.as_str()),
        &mut warnings,
    )
    .await?;
    phase.ok();
    // An explicit memory reference is the cheapest cross-reference the House
    // has, so it is answered by primary key before any ranked lane runs; the
    // reference tokens then leave the ranked vocabulary so a resolved ID can
    // never be reported as a missing term.
    let phase = Phase::start(span, "recall.reference");
    let references = memory_references(query);
    let mut exact_candidates = resolve_memory_references(
        pool,
        &rooms,
        &scope,
        &references,
        &evidence::query_terms(query),
        projection,
        &mut warnings,
    )
    .await?;
    phase.ok();
    // A request that names references and nothing else (`memories 4520, 4516
    // and 999`) is a primary-key read: the resolved records in reference
    // order, the missing/refused warnings, their thread neighbors, and no
    // ranked lane. The words `memories` and `and` are not evidence of
    // anything, so they must never rank unrelated filler under the answer.
    if references.only_references(query) {
        if projection.is_manual() {
            apply_manual_record_cap(
                &mut exact_candidates,
                &mut warnings,
                semantic_top_k.max(content_top_k) as usize,
            );
        }
        let mut retrieval_candidates = exact_candidates;
        attach_memory_links(pool, span, &scope, &mut retrieval_candidates).await?;
        return Ok(RecallResult {
            ok: true,
            query: query.to_owned(),
            found: !retrieval_candidates.is_empty(),
            source: "rust-postgres",
            projection: projection.as_str(),
            mode: mode.as_str(),
            warnings,
            retrieval_candidates,
            canon_matches: Vec::new(),
            semantic_chunks: Vec::new(),
            content_chunks: Vec::new(),
            date_matches: Vec::new(),
            query_dates: Vec::new(),
            taxonomy: serde_json::json!({"rooms":rooms,"memoryTypes":[],"threadKeys":[],"namedEntities":[]}),
            cluster_staleness: None,
            cluster_resonance: None,
            rerank_candidates: None,
        });
    }
    let query_dates = query_dates(query);
    let query_terms = references.strip_terms(query_terms(query));
    let content_patterns = like_patterns(&query_terms);
    let canon_terms = references.strip_terms(lookup_terms(query));
    let canon_patterns = like_patterns(&canon_terms);
    let vector_text = match (cfg.embedding_mode, cfg.embed_url.as_deref()) {
        (EmbeddingMode::Disabled, _) => {
            warnings.push("semantic lane absent: embedding disabled in production".to_string());
            None
        }
        (EmbeddingMode::DisabledForTest, _) => {
            warnings.push("semantic lane absent: embedding disabled for isolated test".to_string());
            None
        }
        (EmbeddingMode::Required, Some(url)) => {
            let mut phase = Phase::start(span, "recall.embed");
            phase.bytes_in(query.len());
            match embed_query(&HTTP_CLIENT, url, &cfg.embed_model, query, EMBED_DIMENSION).await {
                Ok(vector) => {
                    phase.ok();
                    Some(vector_literal(&vector))
                }
                Err(e) => {
                    phase.degraded(match e {
                        EmbedError::Timeout(_) => "embed_timeout",
                        EmbedError::Failed(_) => "app_error.embedding",
                    });
                    warnings.push(format!("semantic lane absent: {e}"));
                    None
                }
            }
        }
        (EmbeddingMode::Required, None) => {
            warnings.push("semantic lane absent: embedding endpoint is required".to_string());
            None
        }
    };
    let decay_now = Utc::now();
    let phase = Phase::start(span, "recall.lexical");
    let bm25f_candidates = load_bm25f_candidates_for_terms(
        pool,
        &rooms,
        &scope,
        &references.strip_terms(bm25f::query_terms(query)),
        temporal_decay,
        decay_now,
        &settings,
        &mut warnings,
        lexical_limit,
    )
    .await?;
    phase.ok();
    let semantic_vocabulary_concepts = match vector_text.as_deref() {
        Some(vector) => {
            let phase = Phase::start(span, "recall.vocabulary");
            match load_semantic_vocabulary_concepts(pool, &rooms, &scope, vector, cfg).await {
                Ok(concepts) => {
                    phase.ok();
                    concepts
                }
                Err(error) => {
                    // A missing/unmigrated/stale vocabulary must never impair exact recall.
                    phase.degraded("recall.vocabulary_absent");
                    warnings.push(format!("semantic lexical bridge absent: {error}"));
                    Vec::new()
                }
            }
        }
        None => Vec::new(),
    };
    let semantic_vocabulary_terms = semantic_vocabulary_terms(&semantic_vocabulary_concepts);
    let phase = Phase::start(span, "recall.semantic_lexical");
    let semantic_lexical_candidates = load_bm25f_candidates_for_terms(
        pool,
        &rooms,
        &scope,
        &semantic_vocabulary_terms,
        temporal_decay,
        decay_now,
        &settings,
        &mut warnings,
        lexical_limit,
    )
    .await?;
    phase.ok();
    let semantic_fetch_limit = (!temporal_decay).then_some(i64::from(semantic_top_k));
    let content_fetch_limit = (!temporal_decay).then_some(i64::from(content_top_k));
    let mut semantic_chunks = Vec::new();
    if let Some(vector_text) = vector_text.as_deref() {
        let lane = SemanticLane {
            pool,
            rooms: &rooms,
            scope: &scope,
            min_similarity: semantic_min_similarity,
            fetch_limit: semantic_fetch_limit,
            temporal_decay,
            decay_now,
            settings: &settings,
            query_terms: &query_terms,
        };
        semantic_chunks = lane
            .search(
                cfg,
                query,
                &references,
                vector_text,
                semantic_top_k > 0,
                &mut warnings,
                span,
            )
            .await?;
    }
    // Without a content term the lane has no filter, and word_similarity over
    // every scoped chunk would rank the filler itself.
    let phase = Phase::start(span, "recall.content");
    let content_rows = if content_patterns.is_empty() {
        Vec::new()
    } else {
        content_lane_rows(
            pool,
            query,
            &rooms,
            &scope,
            content_min_similarity,
            content_fetch_limit,
            &content_patterns,
            origami::boats::MEMORY_KIND,
        )
        .await?
    };
    phase.ok();
    let mut content_chunks = Vec::new();
    for row in content_rows {
        let sim: f64 = row.try_get("sim")?;
        let source_path: String = row.try_get("source_path")?;
        let title: Option<String> = row.try_get("title")?;
        let heading_path: Option<String> = row.try_get("heading_path")?;
        let body: String = row.try_get("body")?;
        let meta: serde_json::Value = row.try_get("meta")?;
        let (durability, temporal_weight) = if temporal_decay {
            memory_temporal_factor(&meta, row.try_get("created_at")?, decay_now, &settings)
        } else {
            (None, 1.0)
        };
        let (matched_terms, missing_terms, coverage) = candidate_terms(
            &query_terms,
            &[
                &source_path,
                title.as_deref().unwrap_or(""),
                heading_path.as_deref().unwrap_or(""),
                &body,
            ],
        );
        let chunk_index = i64::from(row.try_get::<i32, _>("chunk_index")?);
        let (excerpt, passage) = source_passage(&body, &query_terms, Some(chunk_index));
        content_chunks.push(serde_json::json!({"memory_id":row.try_get::<i64,_>("memory_id")?,"source_path":source_path,"title":title,"heading_path":heading_path,"body":excerpt,"passage":passage,"char_start":row.try_get::<i32,_>("char_start")?,"char_end":row.try_get::<i32,_>("char_end")?,"chunk_index":chunk_index,"ws":sim,"durability":durability,"temporal_weight":temporal_weight,"matched_terms":matched_terms,"missing_terms":missing_terms,"term_coverage":coverage,"evidence":"lexical word_similarity"}));
    }
    if temporal_decay {
        semantic_chunks.sort_by(|left, right| compare_weighted_lane(left, right, "sim"));
        content_chunks.sort_by(|left, right| compare_weighted_lane(left, right, "ws"));
    }
    semantic_chunks.truncate(semantic_top_k as usize);
    content_chunks.truncate(content_top_k as usize);
    let mut date_matches = Vec::new();
    if !query_dates.is_empty() {
        let phase = Phase::start(span, "recall.dates");
        let dates_sql = format!(
            "SELECT source_path,title,body,date,dates
             FROM memories m
             WHERE room = ANY($1::text[])
               AND archived_at IS NULL
               AND superseded_by IS NULL
               AND COALESCE(type,'') <> $3
               AND dates && $2::date[]{}
             ORDER BY source_path
             LIMIT $4",
            scope.predicate("m", 5)
        );
        let rows = scope
            .bind(
                sqlx::query(&dates_sql)
                    .bind(&rooms)
                    .bind(&query_dates)
                    .bind(origami::boats::MEMORY_KIND)
                    .bind(if projection.is_manual() {
                        manual_limit
                    } else {
                        5
                    }),
            )
            .fetch_all(pool)
            .await?;
        for row in rows {
            let source_path: String = row.try_get("source_path")?;
            let title: Option<String> = row.try_get("title")?;
            let body: String = row.try_get("body")?;
            let dates: Vec<NaiveDate> = row.try_get("dates")?;
            let (matched_terms, missing_terms, coverage) = candidate_terms(
                &query_terms,
                &[&source_path, title.as_deref().unwrap_or(""), &body],
            );
            date_matches.push(serde_json::json!({"source_path":source_path,"title":title,"body_excerpt":bounded_excerpt(&body),"excerpt":bounded_excerpt(&body),"date":row.try_get::<Option<NaiveDate>,_>("date")?.map(|d|d.to_string()),"dates":dates.into_iter().map(|d|d.to_string()).collect::<Vec<_>>(),"score":1.0,"reason":"date match","matched_terms":matched_terms,"missing_terms":missing_terms,"term_coverage":coverage}));
        }
        phase.ok();
    }
    let phase = Phase::start(span, "recall.threads");
    let threads_sql = format!(
        "SELECT DISTINCT ON (m.id) m.id AS memory_id,m.source_path,
                coalesce(m.title,'') AS title,t.thread_key,m.body,
                GREATEST(similarity(t.thread_key,$2),
                         similarity(coalesce(ref.context,''),$2))::double precision AS rank
         FROM memory_thread_refs ref
         JOIN thread_events event ON event.id=ref.event_id
         JOIN threads t ON t.id=event.thread_id
         JOIN memories m ON m.id=event.memory_id
         WHERE m.room = ANY($1::text[]) AND m.archived_at IS NULL
           AND m.superseded_by IS NULL
           AND COALESCE(m.type,'') <> $4
           AND (t.thread_key ILIKE ANY($3::text[])
                OR ref.context ILIKE ANY($3::text[])
                OR m.source_path ILIKE ANY($3::text[])){}
         ORDER BY m.id,rank DESC,t.thread_key
         LIMIT $5",
        scope.predicate("m", 6)
    );
    let thread_rows = scope
        .bind(
            sqlx::query(&threads_sql)
                .bind(&rooms)
                .bind(query)
                .bind(&content_patterns)
                .bind(origami::boats::MEMORY_KIND)
                .bind(if projection.is_manual() {
                    manual_limit
                } else {
                    8
                }),
        )
        .fetch_all(pool)
        .await?;
    phase.ok();
    let phase = Phase::start(span, "recall.fuse");
    let mut fused: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    for (rank, c) in semantic_chunks.iter().enumerate() {
        let key = format!(
            "{}#{}",
            c["memory_id"].as_i64().unwrap_or(0),
            c["chunk_index"].as_i64().unwrap_or(0)
        );
        let score = (c["sim"].as_f64().unwrap_or(0.0) * settings.recall_semantic_similarity_weight
            + 1.0 / (rank as f64 + 1.0) * settings.recall_semantic_rank_weight)
            * c["temporal_weight"].as_f64().unwrap_or(1.0);
        let mut reasons = vec![c["evidence"].as_str().unwrap_or(SEMANTIC_ORIGINAL_EVIDENCE)];
        if c["temporal_weight"].as_f64().unwrap_or(1.0) < 1.0 {
            reasons.push("durability-shaped temporal decay");
        }
        fused.insert(key, serde_json::json!({"memory_id":c["memory_id"],"source_path":c["source_path"],"title":c["title"],"heading_path":c["heading_path"],"excerpt":c["body"],"passage":c["passage"],"sources":[c["source_path"]],"term_coverage":c["term_coverage"],"matched_terms":c["matched_terms"],"missing_terms":c["missing_terms"],"score":score,"semantic_score":c["sim"],"durability":c["durability"],"temporal_weight":c["temporal_weight"],"reasons":reasons,"source":"semantic","chunk_index":c["chunk_index"]}));
    }
    for (rank, c) in content_chunks.iter().enumerate() {
        let key = format!(
            "{}#{}",
            c["memory_id"].as_i64().unwrap_or(0),
            c["chunk_index"].as_i64().unwrap_or(0)
        );
        let score = (c["ws"].as_f64().unwrap_or(0.0) * settings.recall_content_similarity_weight
            + 1.0 / (rank as f64 + 1.0) * settings.recall_content_rank_weight)
            * c["temporal_weight"].as_f64().unwrap_or(1.0);
        let decayed = c["temporal_weight"].as_f64().unwrap_or(1.0) < 1.0;
        let decay_reason = if decayed {
            vec!["durability-shaped temporal decay"]
        } else {
            Vec::new()
        };
        if let Some(existing) = fused.get_mut(&key) {
            existing["score"] =
                serde_json::json!(existing["score"].as_f64().unwrap_or(0.0) + score);
            existing["content_score"] = c["ws"].clone();
            existing["source"] = serde_json::json!("semantic+content");
            existing["durability"] = c["durability"].clone();
            existing["temporal_weight"] = c["temporal_weight"].clone();
            let semantic_reason = existing["reasons"][0]
                .as_str()
                .unwrap_or(SEMANTIC_ORIGINAL_EVIDENCE)
                .to_owned();
            let mut reasons = vec![semantic_reason.as_str(), "lexical word_similarity"];
            if decayed {
                reasons.push("durability-shaped temporal decay");
            }
            existing["reasons"] = serde_json::json!(reasons);
        } else {
            fused.insert(key, serde_json::json!({"memory_id":c["memory_id"],"source_path":c["source_path"],"title":c["title"],"heading_path":c["heading_path"],"excerpt":c["body"],"passage":c["passage"],"sources":[c["source_path"]],"term_coverage":c["term_coverage"],"matched_terms":c["matched_terms"],"missing_terms":c["missing_terms"],"score":score,"content_score":c["ws"],"durability":c["durability"],"temporal_weight":c["temporal_weight"],"reasons":if decay_reason.is_empty() { serde_json::json!(["lexical word_similarity"]) } else { serde_json::json!(["lexical word_similarity","durability-shaped temporal decay"]) },"source":"content","chunk_index":c["chunk_index"]}));
        }
    }
    let max_bm25f_score = bm25f_candidates
        .first()
        .map(|candidate| weighted_lane_score(candidate, "bm25f_score"))
        .unwrap_or(1.0)
        .max(f64::EPSILON);
    for (rank, candidate) in bm25f_candidates.iter().enumerate() {
        let memory_id = candidate["memory_id"].as_i64().unwrap_or_default();
        let chunk_index = candidate["chunk_index"].as_i64().unwrap_or_default();
        let exact_key = format!("{memory_id}#{chunk_index}");
        let existing_key = if fused.contains_key(&exact_key) {
            Some(exact_key.clone())
        } else {
            fused
                .iter()
                .find(|(_, entry)| entry["memory_id"].as_i64() == Some(memory_id))
                .map(|(key, _)| key.clone())
        };
        let normalized = weighted_lane_score(candidate, "bm25f_score") / max_bm25f_score;
        let lane_score = normalized * 0.6 + 1.0 / (rank as f64 + 1.0) * 0.4;
        if let Some(existing_key) = existing_key {
            let existing = fused
                .get_mut(&existing_key)
                .expect("selected BM25F fusion key must exist");
            existing["score"] =
                serde_json::json!(existing["score"].as_f64().unwrap_or_default() + lane_score);
            existing["bm25f_score"] = candidate["bm25f_score"].clone();
            existing["bm25f_fields"] = candidate["bm25f_fields"].clone();
            // Only this lane selects the memory's type and age, so it hands
            // them to an entry another lane opened.
            existing["memory_type"] = candidate["memory_type"].clone();
            existing["memory_age_days"] = candidate["memory_age_days"].clone();
            let source = existing["source"].as_str().unwrap_or("candidate");
            if !source.split('+').any(|part| part == "bm25f") {
                existing["source"] = serde_json::json!(format!("{source}+bm25f"));
            }
            if let Some(reasons) = existing["reasons"].as_array_mut()
                && !reasons
                    .iter()
                    .any(|reason| reason.as_str() == Some("BM25F field-aware lexical score"))
            {
                reasons.push(serde_json::json!("BM25F field-aware lexical score"));
            }
            continue;
        }
        let decayed = candidate["temporal_weight"].as_f64().unwrap_or(1.0) < 1.0;
        let reasons = if decayed {
            serde_json::json!([
                "BM25F field-aware lexical score",
                "durability-shaped temporal decay"
            ])
        } else {
            serde_json::json!(["BM25F field-aware lexical score"])
        };
        fused.insert(
            exact_key,
            serde_json::json!({
                "memory_id": candidate["memory_id"],
                "source_path": candidate["source_path"],
                "title": candidate["title"],
                "heading_path": candidate["heading_path"],
                "excerpt": candidate["body"],
                "passage": candidate["passage"],
                "sources": [candidate["source_path"].clone()],
                "term_coverage": candidate["term_coverage"],
                "matched_terms": candidate["matched_terms"],
                "missing_terms": candidate["missing_terms"],
                "score": lane_score,
                "bm25f_score": candidate["bm25f_score"],
                "bm25f_fields": candidate["bm25f_fields"],
                "durability": candidate["durability"],
                "temporal_weight": candidate["temporal_weight"],
                "reasons": reasons,
                "source": "bm25f",
                "chunk_index": candidate["chunk_index"],
                "memory_type": candidate["memory_type"],
                "memory_age_days": candidate["memory_age_days"],
            }),
        );
    }
    let max_semantic_lexical_score = semantic_lexical_candidates
        .first()
        .map(|candidate| weighted_lane_score(candidate, "bm25f_score"))
        .unwrap_or(1.0)
        .max(f64::EPSILON);
    for (rank, candidate) in semantic_lexical_candidates.iter().enumerate() {
        let memory_id = candidate["memory_id"].as_i64().unwrap_or_default();
        // Exact BM25F has already been fused. It always owns a matching memory;
        // this lane can only introduce otherwise-unseen candidates.
        if fused
            .values()
            .any(|entry| entry["memory_id"].as_i64() == Some(memory_id))
        {
            continue;
        }
        let normalized = weighted_lane_score(candidate, "bm25f_score") / max_semantic_lexical_score;
        let lane_score = normalized * settings.recall_semantic_lexical_score_weight
            + 1.0 / (rank as f64 + 1.0) * settings.recall_semantic_lexical_rank_weight;
        let chunk_index = candidate["chunk_index"].as_i64().unwrap_or_default();
        fused.insert(
            format!("{memory_id}#{chunk_index}"),
            serde_json::json!({
                "memory_id": candidate["memory_id"],
                "source_path": candidate["source_path"],
                "title": candidate["title"],
                "heading_path": candidate["heading_path"],
                "excerpt": candidate["body"],
                "passage": candidate["passage"],
                "sources": [candidate["source_path"].clone()],
                "term_coverage": candidate["term_coverage"],
                "matched_terms": candidate["matched_terms"],
                "missing_terms": candidate["missing_terms"],
                "score": lane_score,
                "semantic_lexical_score": candidate["bm25f_score"],
                "semantic_lexical_fields": candidate["bm25f_fields"],
                "semantic_lexical_concepts": &semantic_vocabulary_concepts,
                "durability": candidate["durability"],
                "temporal_weight": candidate["temporal_weight"],
                "reasons": ["semantic vocabulary expansion BM25F score"],
                "source": "semantic_lexical_bm25f",
                "chunk_index": candidate["chunk_index"],
                "memory_type": candidate["memory_type"],
                "memory_age_days": candidate["memory_age_days"],
            }),
        );
    }
    for row in &thread_rows {
        let memory_id: i64 = row.try_get("memory_id")?;
        let source_path: String = row.try_get("source_path")?;
        let thread_key: String = row.try_get("thread_key")?;
        let title: String = row.try_get("title")?;
        let body: String = row.try_get("body")?;
        let rank: f64 = row.try_get("rank")?;
        // A named thread is a deliberate authoring act, so it carries weight even when
        // trigram similarity is low; the floor keeps a real key from scoring as noise.
        let score = settings.recall_thread_base_weight + rank * settings.recall_thread_rank_weight;
        if let Some(existing) = fused
            .values_mut()
            .find(|entry| entry["memory_id"].as_i64() == Some(memory_id))
        {
            existing["score"] =
                serde_json::json!(existing["score"].as_f64().unwrap_or(0.0) + score);
            existing["thread_key"] = serde_json::json!(thread_key);
            if let Some(reasons) = existing["reasons"].as_array_mut() {
                reasons.push(serde_json::json!("lexical thread key"));
            }
            continue;
        }
        let (matched_terms, missing_terms, coverage) =
            candidate_terms(&query_terms, &[&source_path, &title, &thread_key, &body]);
        let (excerpt, passage) = source_passage(&body, &query_terms, None);
        fused.insert(
            format!("{memory_id}#thread"),
            serde_json::json!({"memory_id":memory_id,"source_path":source_path.clone(),"title":title,"heading_path":"","excerpt":excerpt,"passage":passage,"sources":[source_path],"term_coverage":coverage,"matched_terms":matched_terms,"missing_terms":missing_terms,"score":score,"thread_key":thread_key,"reasons":["lexical thread key"],"source":"thread","chunk_index":0}),
        );
    }
    // An exact reference already owns its memory: a ranked chunk of the same
    // row would only repeat it below, so the exact row takes the memory's one
    // seat and leads the evidence ahead of the ranked cap.
    let exact_memory_ids = exact_candidates
        .iter()
        .filter_map(|candidate| candidate["memory_id"].as_i64())
        .collect::<BTreeSet<_>>();
    let mut retrieval_candidates: Vec<_> = fused
        .into_values()
        .filter(|candidate| {
            candidate["memory_id"]
                .as_i64()
                .is_none_or(|memory_id| !exact_memory_ids.contains(&memory_id))
        })
        .collect();
    // The mode profile rides the fused score. Only the two BM25F lanes select
    // `m.type` and the memory's age; semantic, content and thread rows that no
    // BM25F row touched carry neither and take the flat multiplier.
    apply_and_order(&profile, &mut retrieval_candidates);
    retrieval_candidates.truncate(semantic_top_k.max(content_top_k) as usize);
    retrieval_candidates.splice(0..0, exact_candidates);
    let rerank_candidates =
        if should_build_rerank_candidates(projection, request.rerank_candidate_top_k()) {
            let phase = Phase::start(span, "recall.rerank_pool");
            match load_bm25f_candidates_for_terms_broad(
                pool,
                &rooms,
                &scope,
                &references.strip_terms(bm25f::query_terms(query)),
                temporal_decay,
                decay_now,
                &settings,
                (request.rerank_candidate_top_k() as usize).saturating_add(exact_memory_ids.len()),
            )
            .await
            {
                Ok(broad) => {
                    let candidates = build_rerank_candidates(
                        &retrieval_candidates,
                        &broad,
                        &exact_memory_ids,
                        request.rerank_candidate_top_k() as usize,
                    );
                    phase.ok();
                    Some(candidates)
                }
                Err(_) => {
                    phase.degraded("recall.rerank_pool_unavailable");
                    None
                }
            }
        } else {
            None
        };
    phase.ok();
    // Manual reads keep complete bodies within the caller's record limit.
    if projection.is_manual() {
        apply_manual_record_cap(
            &mut retrieval_candidates,
            &mut warnings,
            semantic_top_k.max(content_top_k) as usize,
        );
        let phase = Phase::start(span, "recall.hydrate");
        hydrate_record_bodies(
            pool,
            &rooms,
            &scope,
            &mut retrieval_candidates,
            &mut warnings,
        )
        .await?;
        phase.ok();
    }
    attach_memory_links(pool, span, &scope, &mut retrieval_candidates).await?;
    // Canon lookup matches three ways, ranked. Tokens alone can never match a
    // multi-word name or a hyphenated alias, which is how 42 of 109 rows went
    // dark; widening to ILIKE/tsvector then lets fuzzy hits evict the row the
    // caller literally named. So: whole-phrase exact, then token or in-query
    // mention exact, then similarity — and only the last tier competes for
    // leftover LIMIT slots. An exact row is authority the caller named, so it
    // carries its complete active assertion; only the similarity tier is
    // excerpted, and that excerpt says so.
    // Person facts enter the mention tier only when the query names their subject.
    let phase = Phase::start(span, "recall.canon");
    let query_phrase = query.trim().to_lowercase();
    let canon_sql = format!(
        r#"WITH tiered AS (
             SELECT id,name,kind,summary,aliases,weighty,pointer_files,
                    (CASE
                       WHEN lower(name) = $5
                         OR EXISTS (SELECT 1 FROM unnest(aliases) a1 WHERE lower(a1) = $5)
                       THEN 0
                       WHEN mentioned_subject.key IS NOT NULL
                         OR (subject IS NULL AND (
                             lower(name) = ANY($2::text[])
                             OR EXISTS (SELECT 1 FROM unnest(aliases) a2 WHERE lower(a2) = ANY($2::text[]))
                             OR (length(name) >= 3 AND strpos($5, lower(name)) > 0)
                             OR EXISTS (SELECT 1 FROM unnest(aliases) a3
                                        WHERE length(a3) >= 3 AND strpos($5, lower(a3)) > 0)))
                       THEN 1
                       ELSE 2
                     END) AS exactness
             FROM named_entities
             LEFT JOIN operators AS mentioned_subject
               ON mentioned_subject.key = named_entities.subject
              AND ($5 ~ ('\m' || mentioned_subject.key || '\M')
                   OR $5 ~ ('\m' || regexp_replace(lower(mentioned_subject.display_name),
                                                  '([\[\]\\.^$|?*+(){{}}])', '\\\1', 'g') || '\M'))
             CROSS JOIN websearch_to_tsquery($6::regconfig, $3) AS tsq
             WHERE room = ANY($1::text[])
               AND authority = 'active'{}
               AND (lower(name) = $5
                    OR EXISTS (SELECT 1 FROM unnest(aliases) alias WHERE lower(alias) = $5)
                    OR mentioned_subject.key IS NOT NULL
                    OR (subject IS NULL AND (
                        lower(name) = ANY($2::text[])
                        OR EXISTS (SELECT 1 FROM unnest(aliases) alias WHERE lower(alias) = ANY($2::text[]))
                        OR (length(name) >= 3 AND strpos($5, lower(name)) > 0)
                        OR EXISTS (SELECT 1 FROM unnest(aliases) alias
                                   WHERE length(alias) >= 3 AND strpos($5, lower(alias)) > 0)
                        OR name ILIKE ANY($4::text[])
                        OR EXISTS (SELECT 1 FROM unnest(aliases) alias WHERE alias ILIKE ANY($4::text[]))))
                    OR summary_tsv @@ tsq)
           )
           SELECT id,name,kind,summary,aliases,weighty,pointer_files,exactness
           FROM tiered
           ORDER BY exactness, weighty DESC, name
           LIMIT $7"#,
        crate::canon_scope::visible("named_entities", 8)
    );
    let canon_rows = sqlx::query(&canon_sql)
        .bind(&rooms)
        .bind(&canon_terms)
        .bind(query)
        .bind(&canon_patterns)
        .bind(&query_phrase)
        .bind(&settings.house_language)
        .bind(if projection.is_manual() {
            i64::from(semantic_top_k.max(content_top_k))
        } else {
            12
        })
        .bind(request.operator().map(|operator| operator.as_str()))
        .fetch_all(pool)
        .await?;
    // The SQL tiers bound the rows; the profile reorders inside one tier, so a
    // mode lifts its own kinds without ever passing an exact row the caller
    // named.
    struct CanonRow {
        id: i64,
        name: String,
        kind: String,
        summary: String,
        aliases: Vec<String>,
        weighty: bool,
        files: serde_json::Value,
        exactness: i32,
    }
    let mut canon_ordered = Vec::with_capacity(canon_rows.len());
    for row in canon_rows {
        canon_ordered.push(CanonRow {
            id: row.try_get("id")?,
            name: row.try_get("name")?,
            kind: row.try_get("kind")?,
            summary: row.try_get("summary")?,
            aliases: row.try_get("aliases")?,
            weighty: row.try_get("weighty")?,
            files: row.try_get("pointer_files")?,
            exactness: row.try_get("exactness")?,
        });
    }
    canon_ordered.sort_by(|left, right| {
        profile.compare_canon(
            &CanonOrder {
                exactness: left.exactness,
                kind: &left.kind,
                weighty: left.weighty,
                name: &left.name,
            },
            &CanonOrder {
                exactness: right.exactness,
                kind: &right.kind,
                weighty: right.weighty,
                name: &right.name,
            },
        )
    });
    let mut canon_matches = Vec::new();
    let mut named_entities = Vec::new();
    for canon in canon_ordered {
        let CanonRow {
            id,
            name,
            kind,
            summary,
            aliases,
            weighty,
            files,
            exactness,
        } = canon;
        let exact = exactness <= 1;
        let truncated = !exact && exceeds_excerpt(&summary);
        let projected = if truncated {
            bounded_excerpt(&summary)
        } else {
            summary.clone()
        };
        canon_matches.push(serde_json::json!({
            "termKey": name,
            "entry": {
                "id": id,
                "type": kind,
                "summary": projected,
                "aliases": aliases,
                "weighty": weighty,
                "exact": exact,
                "truncated": truncated,
                "full_read": truncated.then(|| format!("canon_read {id}")),
                "files": protocol_pointer_files(&files),
            }
        }));
        named_entities.push(name);
    }
    phase.ok();
    let phase = Phase::start(span, "recall.taxonomy");
    let memory_types_sql = format!(
        "SELECT DISTINCT type
         FROM memories m
         WHERE room = ANY($1::text[])
           AND archived_at IS NULL
           AND superseded_by IS NULL
           AND COALESCE(type,'') <> $2{}
         ORDER BY type
         LIMIT 20",
        scope.predicate("m", 3)
    );
    let memory_types: Vec<String> = scope
        .bind_scalar(
            sqlx::query_scalar(&memory_types_sql)
                .bind(&rooms)
                .bind(origami::boats::MEMORY_KIND),
        )
        .fetch_all(pool)
        .await?;
    let thread_keys_sql = format!(
        "SELECT DISTINCT t.thread_key
         FROM threads t
         JOIN thread_events event ON event.thread_id=t.id
         JOIN memories m ON m.id=event.memory_id
         WHERE m.room = ANY($1::text[])
           AND m.archived_at IS NULL
           AND m.superseded_by IS NULL
           AND COALESCE(m.type,'') <> $2{}
         ORDER BY t.thread_key
         LIMIT 20",
        scope.predicate("m", 3)
    );
    let thread_keys: Vec<String> = scope
        .bind_scalar(
            sqlx::query_scalar(&thread_keys_sql)
                .bind(&rooms)
                .bind(origami::boats::MEMORY_KIND),
        )
        .fetch_all(pool)
        .await?;
    let taxonomy = serde_json::json!({"rooms":rooms,"memoryTypes":memory_types,"threadKeys":thread_keys,"namedEntities":named_entities});
    phase.ok();
    let phase = Phase::start(span, "recall.cluster");
    let cluster_staleness = cluster_staleness(pool, None)
        .await
        .ok()
        .and_then(|s| serde_json::to_value(s).ok());
    let cluster_resonance = if let Some(v) = vector_text.as_deref() {
        cluster_resonance(pool, v, &rooms, &scope).await.ok()
    } else {
        None
    };
    if cluster_staleness.is_some() && (vector_text.is_none() || cluster_resonance.is_some()) {
        phase.ok();
    } else {
        phase.degraded("recall.cluster_absent");
    }
    Ok(RecallResult {
        ok: true,
        query: query.to_owned(),
        found: !retrieval_candidates.is_empty()
            || !canon_matches.is_empty()
            || !date_matches.is_empty(),
        source: "rust-postgres",
        projection: projection.as_str(),
        mode: mode.as_str(),
        warnings,
        retrieval_candidates,
        canon_matches,
        semantic_chunks,
        content_chunks,
        date_matches,
        query_dates: query_dates
            .into_iter()
            .map(|d| serde_json::json!(d.to_string()))
            .collect(),
        taxonomy,
        cluster_staleness,
        cluster_resonance,
        rerank_candidates,
    })
}

#[cfg(test)]
mod tests {
    use super::evidence::{
        build_rerank_candidates, candidate_terms, lookup_terms, query_terms,
        should_build_rerank_candidates, source_passage, subject_retry_text,
    };
    use super::memory_reference::{MemoryReferences, memory_references};
    use crate::bm25f;
    use hearth::RecallProjection;
    use std::collections::BTreeSet;

    const CASUAL_BEND2: &str = "i don't remember exactly lol what we did around bend2 uwu xzclkm";

    #[test]
    fn source_passage_reaches_beyond_the_old_head_with_scalar_offsets() {
        let body = format!(
            "{}İ𝔽 bridge target evidence {}",
            "🦊".repeat(1500),
            "z".repeat(600)
        );
        let terms = query_terms("bridge target");
        let (excerpt, passage) = source_passage(&body, &terms, Some(7));

        assert!(passage.char_start > 1200);
        assert_eq!(passage.chunk_index, Some(7));
        assert!(excerpt.contains("bridge target"));
        assert!(excerpt.chars().count() <= 384);
        assert_eq!(
            excerpt,
            body.chars()
                .skip(passage.char_start as usize)
                .take((passage.char_end - passage.char_start) as usize)
                .collect::<String>()
        );
        assert_eq!(source_passage(&body, &terms, Some(7)).0, excerpt);
    }

    #[test]
    fn source_passage_prefers_distinct_terms_and_keeps_source_punctuation() {
        let body = format!(
            "{}{} bridge target… ending",
            "bridge ".repeat(100),
            "x".repeat(600)
        );
        let (excerpt, passage) = source_passage(&body, &query_terms("bridge target"), None);

        assert!(excerpt.contains("bridge target… ending"));
        assert_eq!(passage.chunk_index, None);
        assert_eq!(passage.char_end, body.chars().count() as u64);
        let (empty, empty_passage) = source_passage("", &[], None);
        assert!(empty.is_empty());
        assert_eq!(empty_passage.char_start, 0);
        assert_eq!(empty_passage.char_end, 0);
        let (head, head_passage) =
            source_passage("𝔽".repeat(500).as_str(), &query_terms("absent"), None);
        assert_eq!(head, "𝔽".repeat(384));
        assert_eq!(head_passage.char_start, 0);
        assert_eq!(head_passage.char_end, 384);
    }

    #[test]
    fn contractions_filler_and_laughter_never_become_lexical_terms() {
        assert_eq!(query_terms(CASUAL_BEND2), vec!["bend2"]);
        assert_eq!(bm25f::query_terms(CASUAL_BEND2), vec!["bend2"]);
        assert_eq!(
            query_terms("eu acho que tipo, né, kkkk o Bend2 rsrs"),
            vec!["bend2"]
        );
        for query in [
            "it won't build bend2",
            "it won’t build bend2",
            "can't build bend2",
        ] {
            assert_eq!(query_terms(query), vec!["bend2", "build"], "{query}");
            assert_eq!(bm25f::query_terms(query), vec!["bend2", "build"], "{query}");
        }
    }

    #[test]
    fn names_and_identifiers_survive_beside_filler() {
        let query = "Sol and Kodo wrote Bend2 HVM4 with Taelin's giga_worker.rs, msvcrt and remember, kkkk hahaha xzclkm zxclkmzxclkm";
        let recall_terms = query_terms(query);
        let lexical_terms = bm25f::query_terms(query);
        for subject in [
            "sol",
            "kodo",
            "bend2",
            "hvm4",
            "taelin",
            "giga_worker.rs",
            "msvcrt",
            "remember",
        ] {
            assert!(recall_terms.iter().any(|term| term == subject), "{subject}");
            assert!(
                lexical_terms.iter().any(|term| term == subject),
                "{subject}"
            );
        }
        assert!(recall_terms.iter().any(|term| term == "taelin's"));
        for filler in ["and", "with", "kkkk", "hahaha", "xzclkm", "zxclkmzxclkm"] {
            assert!(!recall_terms.iter().any(|term| term == filler), "{filler}");
            assert!(!lexical_terms.iter().any(|term| term == filler), "{filler}");
        }
    }

    #[test]
    fn canon_lookup_keeps_a_name_that_is_also_filler() {
        let query = "what does Like mean lol";
        assert!(lookup_terms(query).iter().any(|term| term == "like"));
        assert_eq!(query_terms(query), vec!["mean"]);
    }

    #[test]
    fn filler_only_query_has_no_terms_and_no_retry() {
        let query = "lol uwu kinda sure man... hahaha don't";
        assert!(query_terms(query).is_empty());
        assert!(bm25f::query_terms(query).is_empty());
        assert_eq!(
            subject_retry_text(query, &MemoryReferences::default()),
            None
        );
    }

    #[test]
    fn subject_retry_keeps_query_order_and_skips_equivalent_text() {
        let none = MemoryReferences::default();
        assert_eq!(
            subject_retry_text(CASUAL_BEND2, &none).as_deref(),
            Some("bend2")
        );
        assert_eq!(
            subject_retry_text(
                "never got playing around bend2 don't remember exactly jev lol",
                &none
            )
            .as_deref(),
            Some("playing bend2 jev")
        );
        assert_eq!(
            subject_retry_text("it won't build bend2", &none).as_deref(),
            Some("build bend2")
        );
        assert_eq!(subject_retry_text("Bend2 HVM4 Taelin", &none), None);
    }

    #[test]
    fn subject_retry_never_embeds_an_exact_reference() {
        let query = "#4197 lol bend2";
        assert_eq!(
            subject_retry_text(query, &memory_references(query)).as_deref(),
            Some("bend2")
        );
    }

    #[test]
    fn term_coverage_counts_only_content_terms() {
        let terms = query_terms(CASUAL_BEND2);
        let subject = candidate_terms(
            &terms,
            &["Sol and Kodo built Bend2 HVM4 assembly. The real subject is Bend2."],
        );
        assert_eq!(subject, (vec!["bend2".to_owned()], Vec::new(), 1.0));
        let decoy = candidate_terms(
            &terms,
            &["i don't remember exactly lol what we did around uwu xzclkm. casual filler only."],
        );
        assert_eq!(decoy, (Vec::new(), vec!["bend2".to_owned()], 0.0));
    }

    #[test]
    fn rerank_pool_is_sidecar_only_and_does_not_mutate_baseline() {
        let baseline = vec![
            serde_json::json!({
                "memory_id": 7,
                "source_path": "memory/7",
                "title": "baseline",
                "heading_path": "",
                "excerpt": "bounded baseline",
                "passage": {"char_start": 1700, "char_end": 1716, "chunk_index": 3},
                "score": 0.9,
                "thread_neighbors": [{"id": 8}],
                "body": "manual body must not cross the sidecar boundary",
                "semanticChunks": [{"body": "raw lane"}],
            }),
            serde_json::json!({
                "memory_id": 9,
                "source_path": "memory/9",
                "title": "exact",
                "excerpt": "exact reference",
                "score": 1.0,
            }),
        ];
        let before = baseline.clone();
        let broad = vec![serde_json::json!({
            "memory_id": 11,
            "source_path": "memory/11",
            "title": "broad",
            "heading_path": "",
            "body": "x".repeat(2_000),
            "bm25f_score": 0.7,
            "canonMatches": [{"termKey": "forbidden"}],
            "contentChunks": [{"body": "raw lane"}],
            "taxonomy": {"rooms": ["lab"]},
        })];
        let sidecar = build_rerank_candidates(&baseline, &broad, &BTreeSet::from([9]), 64);

        assert_eq!(baseline, before);
        assert_eq!(sidecar[0]["passage"], baseline[0]["passage"]);
        assert_eq!(
            sidecar
                .iter()
                .filter_map(|candidate| candidate["memory_id"].as_i64())
                .collect::<Vec<_>>(),
            vec![7, 11]
        );
        assert!(sidecar.iter().all(|candidate| {
            candidate.get("body").is_none()
                && candidate.get("thread_neighbors").is_none()
                && candidate.get("canonMatches").is_none()
                && candidate.get("semanticChunks").is_none()
                && candidate.get("contentChunks").is_none()
                && candidate.get("taxonomy").is_none()
                && candidate["excerpt"]
                    .as_str()
                    .is_some_and(|excerpt| excerpt.chars().count() <= 384)
        }));
    }

    #[test]
    fn rerank_pool_honors_requested_bound_and_exact_precedence() {
        let broad = (1..=10)
            .map(|memory_id| {
                serde_json::json!({
                    "memory_id": memory_id,
                    "source_path": format!("memory/{memory_id}"),
                    "title": "",
                    "excerpt": "candidate",
                    "score": memory_id as f64,
                })
            })
            .collect::<Vec<_>>();
        let sidecar = build_rerank_candidates(&[], &broad, &BTreeSet::from([10]), 3);
        assert_eq!(sidecar.len(), 3);
        assert!(!sidecar.iter().any(|candidate| candidate["memory_id"] == 10));
    }

    #[test]
    fn rerank_sidecar_is_automatic_only() {
        assert!(should_build_rerank_candidates(RecallProjection::Auto, 1));
        assert!(!should_build_rerank_candidates(RecallProjection::Auto, 0));
        assert!(!should_build_rerank_candidates(
            RecallProjection::Manual,
            64
        ));
    }
}
