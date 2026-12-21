//! PostgreSQL persistence for House spells (migration `0053_spells.sql`, issue #44).
//!
//! Stores:
//! - `spells`: live enabled/disabled registry and room-over-house overrides
//! - `spell_tier_chains`: portable tier to concrete model-chain bindings
//! - `spell_casts`: durable cast receipts and model-honesty records
//! - `spell_eval_runs`: longitudinal eval scorecards keyed by `git_sha`

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use hearth::spells::{
    CastOutcome, EvalVerdict, HOUSE_SCOPE, ModelHonesty, SpellCastInput, SpellDefinition,
    SpellEvalRunInput, TierChain, validate_git_sha, validate_scope, validate_slug,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgPool, types::Json};

use crate::AppError;

pub const MAX_RECENT_CASTS_LIMIT: i64 = 500;

fn default_true() -> bool {
    true
}

fn default_recent_casts_limit() -> i64 {
    20
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SpellListParams {
    pub room: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SpellUpsertParams {
    pub room: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub definition: SpellDefinition,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SpellTierChainsResolveParams {
    pub room: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SpellTierChainUpsertParams {
    pub room: String,
    pub tier: String,
    pub chain: Vec<String>,
    #[serde(default = "default_true")]
    pub strict_models: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SpellCastsListParams {
    pub room: String,
    #[serde(default)]
    pub spell_id: Option<String>,
    #[serde(default)]
    pub all_rooms: bool,
    #[serde(default = "default_recent_casts_limit")]
    pub limit: i64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SpellEvalLatestParams {
    pub spell_id: String,
    #[serde(default)]
    pub git_sha: Option<String>,
}

/// Stored row from `spells`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredSpell {
    pub spell_id: String,
    pub scope: String,
    pub version: String,
    pub git_sha: Option<String>,
    pub enabled: bool,
    pub definition: SpellDefinition,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Stored row from `spell_tier_chains`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredTierChain {
    pub tier: String,
    pub scope: String,
    pub chain: Vec<String>,
    pub strict_models: bool,
    pub updated_at: DateTime<Utc>,
}

impl StoredTierChain {
    pub fn into_tier_chain(self) -> TierChain {
        TierChain {
            tier: self.tier,
            scope: self.scope,
            chain: self.chain,
            strict_models: self.strict_models,
        }
    }
}

/// Stored row from `spell_casts`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredSpellCast {
    pub cast_id: String,
    pub spell_id: String,
    pub spell_version: String,
    pub git_sha: Option<String>,
    pub room: String,
    pub harness: String,
    pub outcome: CastOutcome,
    pub reason: Option<String>,
    pub model_honesty: ModelHonesty,
    pub manifest_count: i32,
    pub covered_count: i32,
    pub not_covered_count: i32,
    pub bounces: i32,
    pub receipt: Value,
    pub created_at: DateTime<Utc>,
}

/// Stored row from `spell_eval_runs`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredSpellEvalRun {
    pub eval_id: String,
    pub spell_id: String,
    pub spell_version: String,
    pub git_sha: String,
    pub verdict: EvalVerdict,
    pub trials: i32,
    pub recall_bp: i32,
    pub false_findings: i32,
    pub fidelity_ok: bool,
    pub coverage_ok: bool,
    pub fallback_ok: bool,
    pub scorecard: Value,
    pub created_at: DateTime<Utc>,
}

type SpellRow = (
    String,
    String,
    String,
    Option<String>,
    bool,
    Json<Value>,
    DateTime<Utc>,
    DateTime<Utc>,
);

type TierChainRow = (String, String, Json<Value>, bool, DateTime<Utc>);

type CastRow = (
    String,
    String,
    String,
    Option<String>,
    String,
    String,
    String,
    Option<String>,
    String,
    i32,
    i32,
    i32,
    i32,
    Json<Value>,
    DateTime<Utc>,
);

type EvalRunRow = (
    String,
    String,
    String,
    String,
    String,
    i32,
    i32,
    i32,
    bool,
    bool,
    bool,
    Json<Value>,
    DateTime<Utc>,
);

fn parse_spell_row(row: SpellRow) -> Result<StoredSpell, AppError> {
    let (spell_id, scope, version, git_sha, enabled, Json(raw_def), created_at, updated_at) = row;
    let definition: SpellDefinition = serde_json::from_value(raw_def)
        .map_err(|err| AppError::Invalid(format!("stored spell '{spell_id}' invalid JSON: {err}")))?;
    definition
        .validate()
        .map_err(|err| AppError::Invalid(err.to_string()))?;
    Ok(StoredSpell {
        spell_id,
        scope,
        version,
        git_sha,
        enabled,
        definition,
        created_at,
        updated_at,
    })
}

fn parse_tier_chain_row(row: TierChainRow) -> Result<StoredTierChain, AppError> {
    let (tier, scope, Json(raw_chain), strict_models, updated_at) = row;
    let chain: Vec<String> = serde_json::from_value(raw_chain).map_err(|err| {
        AppError::Invalid(format!(
            "stored tier chain '{tier}' ({scope}) invalid JSON: {err}"
        ))
    })?;
    let validated = TierChain {
        tier: tier.clone(),
        scope: scope.clone(),
        chain: chain.clone(),
        strict_models,
    };
    validated
        .validate()
        .map_err(|err| AppError::Invalid(err.to_string()))?;
    Ok(StoredTierChain {
        tier,
        scope,
        chain,
        strict_models,
        updated_at,
    })
}

fn parse_cast_row(row: CastRow) -> Result<StoredSpellCast, AppError> {
    let (
        cast_id,
        spell_id,
        spell_version,
        git_sha,
        room,
        harness,
        outcome_raw,
        reason,
        honesty_raw,
        manifest_count,
        covered_count,
        not_covered_count,
        bounces,
        Json(receipt),
        created_at,
    ) = row;
    let outcome = CastOutcome::parse(&outcome_raw).map_err(|err| AppError::Invalid(err.to_string()))?;
    let model_honesty =
        ModelHonesty::parse(&honesty_raw).map_err(|err| AppError::Invalid(err.to_string()))?;
    Ok(StoredSpellCast {
        cast_id,
        spell_id,
        spell_version,
        git_sha,
        room,
        harness,
        outcome,
        reason,
        model_honesty,
        manifest_count,
        covered_count,
        not_covered_count,
        bounces,
        receipt,
        created_at,
    })
}

fn parse_eval_run_row(row: EvalRunRow) -> Result<StoredSpellEvalRun, AppError> {
    let (
        eval_id,
        spell_id,
        spell_version,
        git_sha,
        verdict_raw,
        trials,
        recall_bp,
        false_findings,
        fidelity_ok,
        coverage_ok,
        fallback_ok,
        Json(scorecard),
        created_at,
    ) = row;
    let verdict =
        EvalVerdict::parse(&verdict_raw).map_err(|err| AppError::Invalid(err.to_string()))?;
    Ok(StoredSpellEvalRun {
        eval_id,
        spell_id,
        spell_version,
        git_sha,
        verdict,
        trials,
        recall_bp,
        false_findings,
        fidelity_ok,
        coverage_ok,
        fallback_ok,
        scorecard,
        created_at,
    })
}

/// Inserts or updates a spell definition at `scope` (`"house"` or a room slug).
pub async fn upsert_spell(
    pool: &PgPool,
    scope: &str,
    enabled: bool,
    definition: &SpellDefinition,
) -> Result<StoredSpell, AppError> {
    validate_scope(scope).map_err(|err| AppError::Invalid(err.to_string()))?;
    definition
        .validate()
        .map_err(|err| AppError::Invalid(err.to_string()))?;
    let definition_json = serde_json::to_value(definition)
        .map_err(|err| AppError::Invalid(format!("serialize spell definition: {err}")))?;

    let row = sqlx::query_as::<_, SpellRow>(
        "INSERT INTO spells (spell_id, scope, version, git_sha, enabled, definition)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (spell_id, scope) DO UPDATE
             SET version = EXCLUDED.version,
                 git_sha = EXCLUDED.git_sha,
                 enabled = EXCLUDED.enabled,
                 definition = EXCLUDED.definition
         RETURNING spell_id, scope, version, git_sha, enabled, definition, created_at, updated_at",
    )
    .bind(&definition.id)
    .bind(scope)
    .bind(&definition.version)
    .bind(definition.git_sha.as_deref())
    .bind(enabled)
    .bind(Json(definition_json))
    .fetch_one(pool)
    .await
    .map_err(AppError::Database)?;

    parse_spell_row(row)
}

/// Lists effective spells for `room`, with room-scoped rows overriding `"house"` rows.
pub async fn list_effective_spells(
    pool: &PgPool,
    room: &str,
) -> Result<Vec<StoredSpell>, AppError> {
    validate_scope(room).map_err(|err| AppError::Invalid(err.to_string()))?;

    let rows = sqlx::query_as::<_, SpellRow>(
        "SELECT DISTINCT ON (spell_id)
                spell_id, scope, version, git_sha, enabled, definition, created_at, updated_at
           FROM spells
          WHERE scope = $1 OR scope = $2
          ORDER BY spell_id ASC,
                   CASE WHEN scope = $1 THEN 0 ELSE 1 END ASC",
    )
    .bind(room)
    .bind(HOUSE_SCOPE)
    .fetch_all(pool)
    .await
    .map_err(AppError::Database)?;

    rows.into_iter().map(parse_spell_row).collect()
}

/// Inserts or updates a tier-to-model chain binding at `chain.scope`.
pub async fn upsert_tier_chain(
    pool: &PgPool,
    chain: &TierChain,
) -> Result<StoredTierChain, AppError> {
    chain
        .validate()
        .map_err(|err| AppError::Invalid(err.to_string()))?;
    let chain_json = serde_json::to_value(&chain.chain)
        .map_err(|err| AppError::Invalid(format!("serialize tier chain: {err}")))?;

    let row = sqlx::query_as::<_, TierChainRow>(
        "INSERT INTO spell_tier_chains (tier, scope, chain, strict_models)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (tier, scope) DO UPDATE
             SET chain = EXCLUDED.chain,
                 strict_models = EXCLUDED.strict_models
         RETURNING tier, scope, chain, strict_models, updated_at",
    )
    .bind(&chain.tier)
    .bind(&chain.scope)
    .bind(Json(chain_json))
    .bind(chain.strict_models)
    .fetch_one(pool)
    .await
    .map_err(AppError::Database)?;

    parse_tier_chain_row(row)
}

/// Resolves effective tier chains for `room`, with room-scoped bindings overriding `"house"`.
pub async fn resolve_tier_chains(
    pool: &PgPool,
    room: &str,
) -> Result<BTreeMap<String, StoredTierChain>, AppError> {
    validate_scope(room).map_err(|err| AppError::Invalid(err.to_string()))?;

    let rows = sqlx::query_as::<_, TierChainRow>(
        "SELECT DISTINCT ON (tier)
                tier, scope, chain, strict_models, updated_at
           FROM spell_tier_chains
          WHERE scope = $1 OR scope = $2
          ORDER BY tier ASC,
                   CASE WHEN scope = $1 THEN 0 ELSE 1 END ASC",
    )
    .bind(room)
    .bind(HOUSE_SCOPE)
    .fetch_all(pool)
    .await
    .map_err(AppError::Database)?;

    let mut out = BTreeMap::new();
    for row in rows {
        let parsed = parse_tier_chain_row(row)?;
        out.insert(parsed.tier.clone(), parsed);
    }
    Ok(out)
}

/// Records one durable cast receipt in `spell_casts`.
pub async fn record_cast(
    pool: &PgPool,
    cast: &SpellCastInput,
) -> Result<StoredSpellCast, AppError> {
    cast.validate()
        .map_err(|err| AppError::Invalid(err.to_string()))?;

    let row = sqlx::query_as::<_, CastRow>(
        "INSERT INTO spell_casts (
             cast_id, spell_id, spell_version, git_sha, room, harness, outcome,
             reason, model_honesty, manifest_count, covered_count,
             not_covered_count, bounces, receipt
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)
         RETURNING cast_id, spell_id, spell_version, git_sha, room, harness,
                   outcome, reason, model_honesty, manifest_count, covered_count,
                   not_covered_count, bounces, receipt, created_at",
    )
    .bind(&cast.cast_id)
    .bind(&cast.spell_id)
    .bind(&cast.spell_version)
    .bind(cast.git_sha.as_deref())
    .bind(&cast.room)
    .bind(&cast.harness)
    .bind(cast.outcome.as_str())
    .bind(cast.reason.as_deref())
    .bind(cast.model_honesty.as_str())
    .bind(cast.manifest_count)
    .bind(cast.covered_count)
    .bind(cast.not_covered_count)
    .bind(cast.bounces)
    .bind(Json(cast.receipt.clone()))
    .fetch_one(pool)
    .await
    .map_err(AppError::Database)?;

    parse_cast_row(row)
}

/// Lists recent cast receipts, optionally filtered by `spell_id` and/or `room`.
pub async fn list_recent_casts(
    pool: &PgPool,
    spell_id: Option<&str>,
    room: Option<&str>,
    limit: i64,
) -> Result<Vec<StoredSpellCast>, AppError> {
    if let Some(id) = spell_id {
        validate_slug("spellId", id).map_err(|err| AppError::Invalid(err.to_string()))?;
    }
    if let Some(r) = room {
        validate_scope(r).map_err(|err| AppError::Invalid(err.to_string()))?;
    }
    if !(1..=MAX_RECENT_CASTS_LIMIT).contains(&limit) {
        return Err(AppError::Invalid(format!(
            "limit must be between 1 and {MAX_RECENT_CASTS_LIMIT}, got {limit}"
        )));
    }

    let rows = sqlx::query_as::<_, CastRow>(
        "SELECT cast_id, spell_id, spell_version, git_sha, room, harness,
                outcome, reason, model_honesty, manifest_count, covered_count,
                not_covered_count, bounces, receipt, created_at
           FROM spell_casts
          WHERE ($1::TEXT IS NULL OR spell_id = $1)
            AND ($2::TEXT IS NULL OR room = $2)
          ORDER BY created_at DESC, cast_id DESC
          LIMIT $3",
    )
    .bind(spell_id)
    .bind(room)
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(AppError::Database)?;

    rows.into_iter().map(parse_cast_row).collect()
}

/// Records one eval scorecard run in `spell_eval_runs`.
pub async fn record_eval_run(
    pool: &PgPool,
    run: &SpellEvalRunInput,
) -> Result<StoredSpellEvalRun, AppError> {
    run.validate()
        .map_err(|err| AppError::Invalid(err.to_string()))?;

    let row = sqlx::query_as::<_, EvalRunRow>(
        "INSERT INTO spell_eval_runs (
             eval_id, spell_id, spell_version, git_sha, verdict, trials,
             recall_bp, false_findings, fidelity_ok, coverage_ok, fallback_ok,
             scorecard
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
         RETURNING eval_id, spell_id, spell_version, git_sha, verdict, trials,
                   recall_bp, false_findings, fidelity_ok, coverage_ok,
                   fallback_ok, scorecard, created_at",
    )
    .bind(&run.eval_id)
    .bind(&run.spell_id)
    .bind(&run.spell_version)
    .bind(&run.git_sha)
    .bind(run.verdict.as_str())
    .bind(run.trials)
    .bind(run.recall_bp)
    .bind(run.false_findings)
    .bind(run.fidelity_ok)
    .bind(run.coverage_ok)
    .bind(run.fallback_ok)
    .bind(Json(run.scorecard.clone()))
    .fetch_one(pool)
    .await
    .map_err(AppError::Database)?;

    parse_eval_run_row(row)
}

/// Returns the latest eval scorecard for `spell_id`, optionally filtered by `git_sha`.
pub async fn latest_eval_run(
    pool: &PgPool,
    spell_id: &str,
    git_sha: Option<&str>,
) -> Result<Option<StoredSpellEvalRun>, AppError> {
    validate_slug("spellId", spell_id).map_err(|err| AppError::Invalid(err.to_string()))?;
    if let Some(sha) = git_sha {
        validate_git_sha(sha).map_err(|err| AppError::Invalid(err.to_string()))?;
    }

    let row = sqlx::query_as::<_, EvalRunRow>(
        "SELECT eval_id, spell_id, spell_version, git_sha, verdict, trials,
                recall_bp, false_findings, fidelity_ok, coverage_ok,
                fallback_ok, scorecard, created_at
           FROM spell_eval_runs
          WHERE spell_id = $1
            AND ($2::TEXT IS NULL OR git_sha = $2)
          ORDER BY created_at DESC, eval_id DESC
          LIMIT 1",
    )
    .bind(spell_id)
    .bind(git_sha)
    .fetch_optional(pool)
    .await
    .map_err(AppError::Database)?;

    row.map(parse_eval_run_row).transpose()
}
