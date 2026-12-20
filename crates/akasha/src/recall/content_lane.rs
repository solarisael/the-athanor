//! The content lane: chunk bodies scored by `word_similarity` against the
//! raw query.
//!
//! Why this lane uses a two-stage scoped scan + Rust trigram pre-filter +
//! PostgreSQL verification (issue #80):
//!
//! Measured on live `solarisael_memory` (15 889 chunks, 8 540 active in
//! `kodo+house`, 198 MB TOAST, read-only `EXPLAIN (ANALYZE, BUFFERS)`):
//!
//! * The single-query shape (`N` `c.body ILIKE $k` OR branches +
//!   `word_similarity($1, c.body)` behind `OFFSET 0`) took:
//!   - 4 terms (27 chars): 420 ms, 34 418 shared buffer hits
//!   - 28 terms (180 chars): 1 934 ms, 82 054 shared buffer hits (7 rows)
//!   - 50 terms (350 chars): 5 094 ms, 89 835 shared buffers (1 row)
//! * Two compounding walls caused the 1–5.5 s tail (p50 1.09 s, p95 3.83 s,
//!   max 8.65 s in `insula.log`):
//!   1. `N` `ILIKE` OR branches detoast/decompress `c.body` up to `N` times
//!      per chunk (~1.05 s and 76k buffer hits on 28 terms alone, without
//!      `word_similarity`). Even a single PG `~*` regex burned 332 ms on 50
//!      terms, and `memory_chunks_body_trgm` `<%` returned 14 485 of 15 889
//!      rows (7.6 s serial lossy recheck).
//!   2. `pg_trgm`'s `word_similarity($1, c.body)` scales linearly with both
//!      distinct query trigrams and chunk length (~0.30 ms/chunk at 27 chars,
//!      ~0.74 ms/chunk at 180 chars, ~1.41 ms/chunk at 350 chars), burning
//!      6–15 CPU-seconds across the 5 700–7 000 chunks that match at least one
//!      of 28–56 `OR ILIKE` terms — even when 0–7 chunks survive `sim >= 0.30`.
//!   3. `OFFSET 0` placed `Gather` underneath `WHERE sim >= $3`, so default
//!      `parallel_tuple_cost = 0.1` could push large-row scans back to serial.
//!
//! Fix:
//! * Stage 1 runs a parallel scoped scan of `(c.id, c.body)` with `SET LOCAL`
//!   planner settings (including `parallel_tuple_cost = 0`). Single-pattern
//!   queries keep `c.body ILIKE $3` so rare 1-term lookups still hit
//!   `memory_chunks_body_trgm` (~20 ms). Multi-pattern queries omit `ILIKE`
//!   from SQL (18.8 ms scan, ~50 ms wire, ~10.5k buffers — O(1) in term count)
//!   while enforcing room, lifecycle, type, and operator scope strictly inside
//!   PostgreSQL.
//! * Stage 2 runs off the async reactor (`spawn_blocking` + scoped worker
//!   threads), applying exact `ILIKE` filtering (deduplicated SIMD alternation)
//!   and `O(|L(body)|)` two-pointer fixed-point pruned `pg_trgm`-compatible
//!   `word_similarity` with a safety margin. When zero candidates survive, the
//!   lane returns immediately with no second query.
//! * Stage 3 hydrates and verifies surviving candidate `c.id`s in the same
//!   transaction using PostgreSQL's own `word_similarity($1, c.body)` and all
//!   scope guards (preserving PostgreSQL's exact collation and tie-breaking).
//!   Measured end-to-end on live `solarisael_memory` (`kodo+house`, 8 540
//!   chunks, release build, 100% bit-for-bit identical results to the old SQL):
//!   - 4 terms (27 chars): 381 ms -> 91 ms (4.2x)
//!   - 12 terms (80 chars): 883 ms -> 174 ms (5.1x)
//!   - 22 terms (180 chars): 1 899 ms -> 221 ms (8.6x)
//!   - 43 terms (350 chars): 4 060 ms -> 270 ms (15.0x)
//!   - 4 terms, `temporal_decay` (1 379 rows): 374 ms -> 131 ms (2.9x)
//!
//! Ceiling & upgrade path (lesson #160): Stage 1 materializes scoped `(c.id,
//! c.body)` rows into Rust memory (~23 MB at 15.9k chunks; ~15 MB for
//! `kodo+house`). That holds comfortably up to ~50k–100k scoped chunks
//! (~100–200 MB); beyond that ceiling, stream Stage 1 in cursor batches or add
//! a compact FTS/trigram posting prefilter before scoring.

use super::scope::ScopeFilter;
use super::trgm::{IlikeMatcher, QueryTrigrams, WordSimScratch};
use crate::config::AppError;
use serde_json::Value;
use sqlx::PgPool;
use sqlx::{Row, postgres::PgRow};
use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::sync::{
    Arc, LazyLock,
    atomic::{AtomicU32, Ordering as AtomicOrdering},
};

/// One round trip that applies all four planner settings for the lane's
/// transaction. `set_config(..., true)` is `SET LOCAL`, so the settings end
/// with the transaction and never leak back into the pooled connection.
/// `$1` is the worker count from [`lane_parallel_workers`].
const LANE_PLANNER_SETTINGS: &str = "SELECT \
     set_config('min_parallel_table_scan_size','0',true),\
     set_config('parallel_setup_cost','10',true),\
     set_config('parallel_tuple_cost','0',true),\
     set_config('max_parallel_workers_per_gather',$1,true)";

/// Conservative margin below `min_similarity` so Stage 2 never drops a chunk
/// that PostgreSQL's `word_similarity` could score at or above the floor.
const SCORE_SAFETY_MARGIN: f64 = 0.01;

/// Margin used when dynamically tightening the top-K cutoff before Stage 3
/// PostgreSQL verification.
const TOP_K_SAFETY_MARGIN: f64 = 0.02;

/// Maximum candidate count for which Stage 3 recomputes `word_similarity` and
/// `ILIKE` in PostgreSQL for every candidate. Above this threshold (e.g.
/// unbounded `temporal_decay` or thousands of `sim = 1.0` ties), Stage 3
/// passes exact ASCII Rust scores via `unnest` and still calls PostgreSQL
/// `word_similarity` for any non-ASCII or near-threshold row.
const STAGE3_DIRECT_VERIFY_LIMIT: usize = 256;

/// Half the logical CPUs, so one lane uses about the physical cores, within
/// 2..=8. The server's `max_parallel_workers` still caps the total.
fn lane_parallel_worker_count() -> usize {
    static WORKERS: LazyLock<usize> = LazyLock::new(|| {
        let logical = std::thread::available_parallelism().map_or(4, usize::from);
        (logical / 2).clamp(2, 8)
    });
    *WORKERS
}

fn lane_parallel_workers() -> &'static str {
    static WORKERS: LazyLock<String> = LazyLock::new(|| lane_parallel_worker_count().to_string());
    &WORKERS
}

/// Stage 1 SQL: parallel scoped scan of candidate chunk bodies.
///
/// Parameters: `$1` rooms, `$2` excluded memory kind. When `single_pattern` is
/// true (`patterns.len() == 1`), `$3` is that sole `ILIKE` pattern so rare
/// single-term queries can still use `memory_chunks_body_trgm`; `scope_filter`
/// then reads the reader key from `$4`. Otherwise `scope_filter` reads from
/// `$3` and Stage 2 evaluates the multi-term `ILIKE` group in one Rust pass.
fn content_lane_scan_sql_scoped(single_pattern: bool, scope_filter: &str) -> String {
    let pattern_clause = if single_pattern {
        "\n  AND c.body ILIKE $3"
    } else {
        ""
    };
    format!(
        "SELECT c.id,c.body
FROM memory_chunks c
JOIN memories m ON m.id=c.memory_id
WHERE m.room = ANY($1::text[])
  AND m.archived_at IS NULL
  AND m.superseded_by IS NULL
  AND COALESCE(m.type,'') <> $2{scope_filter}{pattern_clause}"
    )
}

/// Stage 3 SQL: hydrate and verify surviving candidate chunk IDs inside the
/// same transaction.
///
/// When `use_precomputed_scores` is false (the normal path, `<= 256`
/// candidates), PostgreSQL computes `word_similarity($1, c.body)` for every
/// candidate. When `use_precomputed_scores` is true (large unbounded
/// `temporal_decay` result sets), Stage 3 joins `unnest($6::bigint[],
/// $7::double precision[])` and reuses the exact Rust `f32` score for
/// ASCII-exact rows well above the floor while still computing PostgreSQL
/// `word_similarity($1, c.body)` for any row marked with sentinel `< 0`
/// (non-ASCII or near-threshold).
fn content_lane_hydrate_sql_scoped(
    recheck_patterns: bool,
    use_precomputed_scores: bool,
    scope_filter: &str,
) -> String {
    if use_precomputed_scores {
        format!(
            "SELECT memory_id,source_path,title,heading_path,body,char_start,char_end,chunk_index,meta,created_at,sim
             FROM (
               SELECT m.id AS memory_id,m.source_path,coalesce(m.title,'') AS title,
                      coalesce(c.heading_path,'') AS heading_path,c.body,c.char_start,c.char_end,
                      c.chunk_index,m.meta AS meta,m.created_at,
                      CASE WHEN cand.sim >= 0 THEN cand.sim
                           ELSE word_similarity($1,c.body)::double precision
                      END AS sim
               FROM unnest($6::bigint[],$7::double precision[]) AS cand(id,sim)
               JOIN memory_chunks c ON c.id=cand.id
               JOIN memories m ON m.id=c.memory_id
               WHERE m.room = ANY($2::text[])
                 AND m.archived_at IS NULL
                 AND m.superseded_by IS NULL
                 AND COALESCE(m.type,'') <> $5{scope_filter}
               OFFSET 0
             ) lane
             WHERE sim >= $3
             ORDER BY sim DESC,source_path,chunk_index
             LIMIT $4"
        )
    } else {
        let pattern_clause = if recheck_patterns {
            "\n             AND c.body ILIKE ANY($7::text[])"
        } else {
            ""
        };
        format!(
            "SELECT memory_id,source_path,title,heading_path,body,char_start,char_end,chunk_index,meta,created_at,sim
             FROM (
               SELECT m.id AS memory_id,m.source_path,coalesce(m.title,'') AS title,
                      coalesce(c.heading_path,'') AS heading_path,c.body,c.char_start,c.char_end,
                      c.chunk_index,m.meta AS meta,m.created_at,
                      word_similarity($1,c.body)::double precision AS sim
               FROM memory_chunks c
               JOIN memories m ON m.id=c.memory_id
               WHERE c.id = ANY($6::bigint[])
                 AND m.room = ANY($2::text[])
                 AND m.archived_at IS NULL
                 AND m.superseded_by IS NULL
                 AND COALESCE(m.type,'') <> $5{scope_filter}{pattern_clause}
               OFFSET 0
             ) lane
             WHERE sim >= $3
             ORDER BY sim DESC,source_path,chunk_index
             LIMIT $4"
        )
    }
}

#[derive(Clone, Copy, Debug)]
struct MinF32(f32);

impl PartialEq for MinF32 {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

impl Eq for MinF32 {}

impl PartialOrd for MinF32 {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for MinF32 {
    fn cmp(&self, other: &Self) -> Ordering {
        // Reversed so `BinaryHeap<MinF32>` pops the smallest score.
        other.0.total_cmp(&self.0)
    }
}

struct ScoredCandidate {
    chunk_id: i64,
    score: f32,
    has_non_ascii: bool,
}

fn select_candidates(
    mut candidates: Vec<ScoredCandidate>,
    min_similarity: f64,
    fetch_limit: Option<i64>,
) -> Vec<ScoredCandidate> {
    let Some(limit_i64) = fetch_limit else {
        return candidates;
    };
    let Ok(limit) = usize::try_from(limit_i64) else {
        return Vec::new();
    };
    if limit == 0 {
        return Vec::new();
    }
    if candidates.len() <= limit {
        return candidates;
    }

    // Find the `limit`-th highest score in O(N) without replicating database
    // collation in Rust: keep every candidate within `TOP_K_SAFETY_MARGIN` of
    // that cutoff and let PostgreSQL break all ties in Stage 3.
    let nth = limit - 1;
    candidates.select_nth_unstable_by(nth, |a, b| b.score.total_cmp(&a.score));
    let kth = candidates[nth].score as f64;
    let floor = (min_similarity - SCORE_SAFETY_MARGIN).max(0.0);
    let cutoff = (kth - TOP_K_SAFETY_MARGIN).max(floor);
    candidates.retain(|c| (c.score as f64) >= cutoff);
    candidates
}

#[cfg(test)]
fn select_candidate_ids(
    candidates: Vec<ScoredCandidate>,
    min_similarity: f64,
    fetch_limit: Option<i64>,
) -> Vec<i64> {
    select_candidates(candidates, min_similarity, fetch_limit)
        .into_iter()
        .map(|c| c.chunk_id)
        .collect()
}

/// Run the content lane in its own transaction, with the planner settings the
/// scan needs.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn content_lane_rows(
    pool: &PgPool,
    query: &str,
    rooms: &[String],
    scope: &ScopeFilter,
    min_similarity: f64,
    fetch_limit: Option<i64>,
    patterns: &[String],
    excluded_kind: &str,
) -> Result<Vec<PgRow>, AppError> {
    run_content_lane(
        pool,
        query,
        rooms,
        scope,
        min_similarity,
        fetch_limit,
        patterns,
        excluded_kind,
        lane_parallel_workers(),
    )
    .await
}

#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub async fn explain_content_lane_for_test(
    pool: &PgPool,
    _query: &str,
    rooms: &[String],
    reader: &str,
    _min_similarity: f64,
    _fetch_limit: Option<i64>,
    patterns: &[String],
    excluded_kind: &str,
) -> Result<Value, AppError> {
    let scope = ScopeFilter::load(pool, Some(reader), &mut Vec::new()).await?;
    let single_pattern = patterns.len() == 1;
    let scope_param = if single_pattern { 4 } else { 3 };
    let mut sql = content_lane_scan_sql_scoped(single_pattern, &scope.predicate("m", scope_param));
    sql.insert_str(0, "EXPLAIN (FORMAT JSON) ");

    let mut tx = pool.begin().await?;
    sqlx::query(LANE_PLANNER_SETTINGS)
        .bind("4")
        .execute(&mut *tx)
        .await?;
    let mut scan = sqlx::query(&sql).bind(rooms).bind(excluded_kind);
    if single_pattern {
        scan = scan.bind(patterns[0].as_str());
    }
    let rows = scope.bind(scan).fetch_all(&mut *tx).await?;
    tx.commit().await?;
    Ok(rows[0].try_get(0)?)
}

struct RawScanRow {
    chunk_id: i64,
    body: String,
}

fn score_scan_batch(
    rows: Vec<RawScanRow>,
    query_trgms: &QueryTrigrams,
    rust_matcher: Option<&IlikeMatcher>,
    min_similarity: f64,
    top_k_cap: Option<usize>,
    worker_threads: usize,
) -> Vec<ScoredCandidate> {
    let skip_rust_scoring = min_similarity <= 0.0 && top_k_cap.is_none();
    let base_cutoff = (min_similarity - SCORE_SAFETY_MARGIN).max(0.0);

    let score_slice = |slice: &[RawScanRow], shared_floor: &AtomicU32| -> Vec<ScoredCandidate> {
        let mut scratch = WordSimScratch::new(query_trgms.len());
        let mut top_scores: BinaryHeap<MinF32> = top_k_cap
            .map(|k| BinaryHeap::with_capacity(k.saturating_add(1)))
            .unwrap_or_default();
        let mut out = Vec::new();

        for row in slice {
            if let Some(matcher) = rust_matcher
                && !matcher.is_match(&row.body)
            {
                continue;
            }
            if skip_rust_scoring {
                out.push(ScoredCandidate {
                    chunk_id: row.chunk_id,
                    score: 0.0,
                    has_non_ascii: false,
                });
                continue;
            }

            let global_floor = f32::from_bits(shared_floor.load(AtomicOrdering::Relaxed)) as f64;
            let dynamic_cutoff = base_cutoff.max(global_floor);
            let sim = scratch.word_similarity_at_least(query_trgms, &row.body, dynamic_cutoff);
            let passes = if min_similarity <= 0.0 && dynamic_cutoff <= 0.0 {
                true
            } else {
                (sim as f64) >= dynamic_cutoff
            };
            if !passes {
                continue;
            }

            let has_non_ascii = !row.body.is_ascii()
                && row.body.chars().any(|c| !c.is_ascii() && c.is_alphanumeric());

            if let Some(k) = top_k_cap {
                let raised = if top_scores.len() < k {
                    top_scores.push(MinF32(sim));
                    top_scores.len() == k
                } else if let Some(min_top) = top_scores.peek()
                    && sim > min_top.0
                {
                    top_scores.pop();
                    top_scores.push(MinF32(sim));
                    true
                } else {
                    false
                };
                if raised && let Some(min_top) = top_scores.peek() {
                    let candidate_floor =
                        ((min_top.0 as f64) - TOP_K_SAFETY_MARGIN).max(0.0) as f32;
                    let candidate_bits = candidate_floor.to_bits();
                    let mut cur = shared_floor.load(AtomicOrdering::Relaxed);
                    while f32::from_bits(cur) < candidate_floor {
                        match shared_floor.compare_exchange_weak(
                            cur,
                            candidate_bits,
                            AtomicOrdering::Relaxed,
                            AtomicOrdering::Relaxed,
                        ) {
                            Ok(_) => break,
                            Err(actual) => cur = actual,
                        }
                    }
                }
            }

            out.push(ScoredCandidate {
                chunk_id: row.chunk_id,
                score: sim,
                has_non_ascii,
            });
        }
        out
    };

    let shared_floor = AtomicU32::new((base_cutoff as f32).to_bits());
    let threads = worker_threads.clamp(1, 8);
    if threads <= 1 || rows.len() < 128 {
        return score_slice(&rows, &shared_floor);
    }

    let chunk_size = rows.len().div_ceil(threads);
    std::thread::scope(|s| {
        let handles: Vec<_> = rows
            .chunks(chunk_size)
            .map(|slice| {
                let shared = &shared_floor;
                s.spawn(move || score_slice(slice, shared))
            })
            .collect();
        let mut merged = Vec::new();
        for handle in handles {
            if let Ok(mut part) = handle.join() {
                merged.append(&mut part);
            }
        }
        merged
    })
}

#[allow(clippy::too_many_arguments)]
async fn run_content_lane(
    pool: &PgPool,
    query: &str,
    rooms: &[String],
    scope: &ScopeFilter,
    min_similarity: f64,
    fetch_limit: Option<i64>,
    patterns: &[String],
    excluded_kind: &str,
    workers: &str,
) -> Result<Vec<PgRow>, AppError> {
    if matches!(fetch_limit, Some(limit) if limit <= 0) {
        return Ok(Vec::new());
    }

    let query_trgms = Arc::new(QueryTrigrams::new(query));
    if query_trgms.is_empty() && min_similarity > 0.0 {
        return Ok(Vec::new());
    }

    let single_pattern = patterns.len() == 1;
    let rust_matcher =
        (!single_pattern && !patterns.is_empty()).then(|| Arc::new(IlikeMatcher::new(patterns)));
    let scope_param = if single_pattern { 4 } else { 3 };
    let scan_sql = content_lane_scan_sql_scoped(single_pattern, &scope.predicate("m", scope_param));

    let mut tx = pool.begin().await?;
    sqlx::query(LANE_PLANNER_SETTINGS)
        .bind(workers)
        .execute(&mut *tx)
        .await?;

    let mut scan = sqlx::query(&scan_sql).bind(rooms).bind(excluded_kind);
    if single_pattern {
        scan = scan.bind(patterns[0].as_str());
    }
    let pg_rows = scope.bind(scan).fetch_all(&mut *tx).await?;
    if pg_rows.is_empty() {
        tx.commit().await?;
        return Ok(Vec::new());
    }

    let mut raw_rows = Vec::with_capacity(pg_rows.len());
    for row in pg_rows {
        raw_rows.push(RawScanRow {
            chunk_id: row.try_get("id")?,
            body: row.try_get("body")?,
        });
    }

    let top_k_cap = fetch_limit.and_then(|limit| usize::try_from(limit).ok());
    let skip_rust_scoring = min_similarity <= 0.0 && top_k_cap.is_none();
    let scoring_threads = lane_parallel_worker_count();
    let query_trgms_bg = Arc::clone(&query_trgms);
    let rust_matcher_bg = rust_matcher.clone();

    let candidates = tokio::task::spawn_blocking(move || {
        score_scan_batch(
            raw_rows,
            &query_trgms_bg,
            rust_matcher_bg.as_deref(),
            min_similarity,
            top_k_cap,
            scoring_threads,
        )
    })
    .await
    .map_err(|err| {
        AppError::Io(std::io::Error::other(format!(
            "content lane scoring task failed: {err}"
        )))
    })?;

    if candidates.is_empty() {
        tx.commit().await?;
        return Ok(Vec::new());
    }

    let selected = select_candidates(candidates, min_similarity, fetch_limit);
    if selected.is_empty() {
        tx.commit().await?;
        return Ok(Vec::new());
    }

    let use_precomputed_scores = !skip_rust_scoring
        && selected.len() > STAGE3_DIRECT_VERIFY_LIMIT
        && !query_trgms.has_non_ascii_alnum();
    let candidate_ids: Vec<i64> = selected.iter().map(|c| c.chunk_id).collect();

    let rows = if use_precomputed_scores {
        let candidate_scores: Vec<f64> = selected
            .iter()
            .map(|c| {
                let s = f64::from(c.score);
                if !c.has_non_ascii && s >= min_similarity + SCORE_SAFETY_MARGIN {
                    s
                } else {
                    -1.0
                }
            })
            .collect();
        let hydrate_sql =
            content_lane_hydrate_sql_scoped(false, true, &scope.predicate("m", 8));
        let hydrate = sqlx::query(&hydrate_sql)
            .bind(query)
            .bind(rooms)
            .bind(min_similarity)
            .bind(fetch_limit)
            .bind(excluded_kind)
            .bind(&candidate_ids)
            .bind(&candidate_scores);
        scope.bind(hydrate).fetch_all(&mut *tx).await?
    } else {
        let recheck_patterns =
            !patterns.is_empty() && candidate_ids.len() <= STAGE3_DIRECT_VERIFY_LIMIT;
        let hydrate_scope_param = if recheck_patterns { 8 } else { 7 };
        let hydrate_sql = content_lane_hydrate_sql_scoped(
            recheck_patterns,
            false,
            &scope.predicate("m", hydrate_scope_param),
        );
        let mut hydrate = sqlx::query(&hydrate_sql)
            .bind(query)
            .bind(rooms)
            .bind(min_similarity)
            .bind(fetch_limit)
            .bind(excluded_kind)
            .bind(&candidate_ids);
        if recheck_patterns {
            hydrate = hydrate.bind(patterns);
        }
        scope.bind(hydrate).fetch_all(&mut *tx).await?
    };
    tx.commit().await?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::{
        LANE_PLANNER_SETTINGS, ScoredCandidate, content_lane_hydrate_sql_scoped,
        content_lane_scan_sql_scoped, select_candidate_ids,
    };

    #[test]
    fn scan_sql_uses_single_ilike_only_for_one_pattern() {
        let single = content_lane_scan_sql_scoped(true, "");
        assert_eq!(single.matches("ILIKE").count(), 1);
        assert!(single.contains("AND c.body ILIKE $3"));
        assert!(!single.contains(" OR "));

        let multi = content_lane_scan_sql_scoped(false, "");
        assert!(!multi.contains("ILIKE"));
        assert!(!multi.contains(" OR "));
        assert!(!multi.contains("word_similarity"));
    }

    #[test]
    fn hydrate_sql_computes_similarity_once_behind_offset_zero() {
        let sql = content_lane_hydrate_sql_scoped(true, false, "");
        assert_eq!(sql.matches("word_similarity(").count(), 1);
        assert!(sql.contains("WHERE c.id = ANY($6::bigint[])"));
        assert!(sql.contains("AND c.body ILIKE ANY($7::text[])"));
        assert!(sql.contains("OFFSET 0"));
        assert!(sql.contains("WHERE sim >= $3"));
        assert!(sql.contains("ORDER BY sim DESC,source_path,chunk_index"));

        let no_recheck = content_lane_hydrate_sql_scoped(false, false, "");
        assert!(!no_recheck.contains("ILIKE"));

        let precomputed = content_lane_hydrate_sql_scoped(false, true, "");
        assert_eq!(precomputed.matches("word_similarity(").count(), 1);
        assert!(precomputed.contains("unnest($6::bigint[],$7::double precision[])"));
        assert!(precomputed.contains("OFFSET 0"));
    }

    #[test]
    fn planner_settings_are_transaction_local_and_one_round_trip() {
        assert_eq!(LANE_PLANNER_SETTINGS.matches("set_config").count(), 4);
        assert_eq!(LANE_PLANNER_SETTINGS.matches(",true)").count(), 4);
        assert!(LANE_PLANNER_SETTINGS.contains("parallel_tuple_cost"));
        assert!(LANE_PLANNER_SETTINGS.starts_with("SELECT "));
    }

    #[test]
    fn select_candidate_ids_keeps_full_tie_band_and_prunes_below_cutoff() {
        let mut candidates = Vec::new();
        for i in 0..200 {
            candidates.push(ScoredCandidate {
                chunk_id: i + 1,
                score: 1.0,
                has_non_ascii: false,
            });
        }
        candidates.push(ScoredCandidate {
            chunk_id: 999,
            score: 0.99,
            has_non_ascii: true,
        });
        candidates.push(ScoredCandidate {
            chunk_id: 1000,
            score: 0.50,
            has_non_ascii: false,
        });

        let ids = select_candidate_ids(candidates, 0.30, Some(8));
        // All 200 tied 1.0 rows plus the 0.99 band member stay for PG's exact collation.
        assert_eq!(ids.len(), 201);
        assert!(ids.contains(&999));
        // Candidate far below kth is pruned.
        assert!(!ids.contains(&1000));
    }

    #[test]
    fn parallel_and_serial_scoring_batches_return_identical_candidates() {
        use super::{RawScanRow, score_scan_batch};
        use crate::recall::trgm::{IlikeMatcher, QueryTrigrams};

        let query = "investigate recall content lane latency on tower and laptop";
        let q = QueryTrigrams::new(query);
        let patterns = vec![
            "%investigate%".to_owned(),
            "%recall%".to_owned(),
            "%content%".to_owned(),
            "%lane%".to_owned(),
            "%latency%".to_owned(),
            "%tower%".to_owned(),
        ];
        let matcher = IlikeMatcher::new(&patterns);

        let make_rows = || -> Vec<RawScanRow> {
            (0..400i64)
                .map(|i| {
                    let body = if i % 40 == 0 {
                        format!("Note {i}: investigate recall content lane latency on tower — done.")
                    } else if i % 13 == 0 {
                        format!("Note {i}: recall latency is measured across tower rooms.")
                    } else {
                        format!("Note {i}: unrelated garden journal entry number {i}.")
                    };
                    RawScanRow { chunk_id: i + 1, body }
                })
                .collect()
        };

        let mut serial = score_scan_batch(make_rows(), &q, Some(&matcher), 0.30, Some(8), 1);
        let mut parallel = score_scan_batch(make_rows(), &q, Some(&matcher), 0.30, Some(8), 4);

        serial.sort_by_key(|c| c.chunk_id);
        parallel.sort_by_key(|c| c.chunk_id);

        // Both runs must find the exact same top-8 candidates (IDs divisible by 40).
        let top_ids: Vec<i64> = (0..400i64).filter(|i| i % 40 == 0).map(|i| i + 1).collect();
        for id in &top_ids {
            assert!(serial.iter().any(|c| c.chunk_id == *id), "serial missed {id}");
            assert!(parallel.iter().any(|c| c.chunk_id == *id), "parallel missed {id}");
        }
        // Every shared candidate must have the exact same f32 score bit-for-bit.
        for p in &parallel {
            if let Some(s) = serial.iter().find(|c| c.chunk_id == p.chunk_id) {
                assert_eq!(p.score.to_bits(), s.score.to_bits());
            }
        }
    }
}
