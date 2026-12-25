//! PostgreSQL spell registry and immutable receipts. The Host supplies authenticated scopes.

use std::collections::{BTreeMap, HashSet};

use hearth::machines::{
    StateAtom,
    spells::{EvalDecisionInput, evaluate_ratchet},
};
use hearth_ids::{CommonsOrRoomKey, NonEmptyText, RoomKey, Slug, UuidLower};
use protocol::commands::runtime::SpellCastRecord;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sqlx::{
    PgPool,
    types::{
        Json, Uuid,
        chrono::{DateTime, Utc},
    },
};

#[derive(Debug)]
pub enum Error {
    Invalid(&'static str),
    Database(sqlx::Error),
}

impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(message) => f.write_str(message),
            Self::Database(_) => f.write_str("spell storage operation failed"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Invalid(_) => None,
            Self::Database(error) => Some(error),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SpellClass {
    MapReduce,
    StatefulWorkflow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProofChecker {
    FileQuote,
    CommandRepro,
    BrowserWalk,
    RepoDiff,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SpellRole {
    pub tier: Slug,
    pub tools: Vec<NonEmptyText<128>>,
    pub prompt_file: NonEmptyText<1024>,
    pub unit: Option<NonEmptyText<128>>,
    pub max_findings_per_target: Option<u32>,
    pub description: Option<NonEmptyText<4096>>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SpellDefinition {
    pub id: Slug,
    pub version: NonEmptyText<128>,
    pub class: SpellClass,
    pub purpose: NonEmptyText<4096>,
    pub git_sha: Option<String>,
    pub inputs_schema: Option<Map<String, Value>>,
    pub roles: BTreeMap<Slug, SpellRole>,
    pub report_schema: Option<Map<String, Value>>,
    pub proof_checkers: Vec<ProofChecker>,
    pub eval_suite: Option<NonEmptyText<1024>>,
    #[serde(default)]
    pub aliases: Vec<Slug>,
    pub bounce_cap: u32,
}

#[derive(Debug, sqlx::FromRow)]
pub struct StoredSpell {
    pub scope: String,
    pub enabled: bool,
    pub definition: Json<SpellDefinition>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, sqlx::FromRow)]
pub struct StoredTierChain {
    pub scope: String,
    pub tier: String,
    pub chain_json: Json<Vec<String>>,
    pub strict_models: bool,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, sqlx::FromRow)]
pub struct StoredCast {
    pub cast_id: Uuid,
    pub registry_scope: String,
    pub room: String,
    pub spell_id: String,
    pub honesty: String,
    pub phase: String,
    pub bounces: i32,
    pub target_digest: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, sqlx::FromRow)]
pub struct StoredEval {
    pub eval_id: Uuid,
    pub registry_scope: String,
    pub spell_id: String,
    pub git_sha: String,
    pub verdict: String,
    pub scorecard: Json<Value>,
    pub created_at: DateTime<Utc>,
}

/// Apply the spell-owned extension to an installed schema v1.
pub async fn install(pool: &PgPool) -> Result<(), Error> {
    let mut tx = pool.begin().await?;
    sqlx::raw_sql(include_str!("../sql/install.sql"))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn upsert_spell(
    pool: &PgPool,
    scope: &CommonsOrRoomKey,
    definition: &SpellDefinition,
    enabled: bool,
) -> Result<StoredSpell, Error> {
    if definition.roles.is_empty() || definition.proof_checkers.is_empty() {
        return Err(Error::Invalid(
            "spell requires worker roles and deterministic proof checkers",
        ));
    }
    if !unique(&definition.proof_checkers) {
        return Err(Error::Invalid("duplicate proof checker"));
    }
    if let Some(sha) = &definition.git_sha {
        validate_git_sha(sha)?;
    }

    Ok(sqlx::query_as("INSERT INTO spells (spell_id, scope, definition, enabled) VALUES ($1,$2,$3,$4)
        ON CONFLICT (spell_id,scope) DO UPDATE SET definition=EXCLUDED.definition, enabled=EXCLUDED.enabled, updated_at=clock_timestamp()
        RETURNING scope, definition, enabled, updated_at")
        .bind(definition.id.as_str()).bind(scope.as_str()).bind(Json(definition)).bind(enabled)
        .fetch_one(pool).await?)
}

/// Disabled overrides are returned, never replaced by an enabled House definition.
pub async fn list_effective_spells(
    pool: &PgPool,
    scope: &CommonsOrRoomKey,
) -> Result<Vec<StoredSpell>, Error> {
    Ok(sqlx::query_as(
        "SELECT DISTINCT ON (spell_id) scope, definition, enabled, updated_at FROM spells
        WHERE scope IN ($1,$2) ORDER BY spell_id, (scope = $1) DESC",
    )
    .bind(scope.as_str())
    .bind(CommonsOrRoomKey::Commons.as_str())
    .fetch_all(pool)
    .await?)
}

pub async fn upsert_tier_chain(
    pool: &PgPool,
    scope: &CommonsOrRoomKey,
    tier: &Slug,
    chain: &[String],
    strict_models: bool,
) -> Result<StoredTierChain, Error> {
    if chain.is_empty()
        || chain.iter().any(|model| {
            model.is_empty() || model.chars().any(|c| c.is_whitespace() || c.is_control())
        })
    {
        return Err(Error::Invalid(
            "chain requires non-empty model IDs without whitespace or controls",
        ));
    }
    if !unique(chain) {
        return Err(Error::Invalid("duplicate model ID"));
    }

    Ok(sqlx::query_as("INSERT INTO spell_tier_chains (scope,tier,chain_json,strict_models) VALUES ($1,$2,$3,$4)
        ON CONFLICT (scope,tier) DO UPDATE SET chain_json=EXCLUDED.chain_json, strict_models=EXCLUDED.strict_models, updated_at=clock_timestamp()
        RETURNING scope,tier,chain_json,strict_models,updated_at")
        .bind(scope.as_str()).bind(tier.as_str()).bind(Json(chain)).bind(strict_models).fetch_one(pool).await?)
}

pub async fn resolve_tier_chains(
    pool: &PgPool,
    scope: &CommonsOrRoomKey,
) -> Result<Vec<StoredTierChain>, Error> {
    Ok(sqlx::query_as("SELECT DISTINCT ON (tier) scope,tier,chain_json,strict_models,updated_at FROM spell_tier_chains
        WHERE scope IN ($1,$2) ORDER BY tier, (scope = $1) DESC")
        .bind(scope.as_str()).bind(CommonsOrRoomKey::Commons.as_str()).fetch_all(pool).await?)
}

/// Persist a validated terminal receipt in the authenticated room, including refused casts.
pub async fn record_cast(
    pool: &PgPool,
    room: &RoomKey,
    cast: &SpellCastRecord,
) -> Result<StoredCast, Error> {
    Ok(sqlx::query_as("INSERT INTO spell_casts (cast_id,room,spell_id,honesty,phase,bounces,target_digest,registry_scope)
        VALUES ($1,$2,$3,$4,$5,$6,$7,
             (SELECT scope FROM (
                 SELECT scope, enabled, definition FROM spells
                 WHERE spell_id=$3 AND scope IN ($2,$8)
                 ORDER BY (scope=$2) DESC LIMIT 1
              ) effective
              WHERE $5='refused' OR (enabled AND $6 <= (definition->>'bounceCap')::bigint)))
        RETURNING cast_id,room,spell_id,honesty,phase,bounces,target_digest,registry_scope,created_at")
        .bind(cast.cast_id().into_inner()).bind(room.as_str()).bind(cast.spell_id().as_str())
        .bind(cast.honesty().as_str()).bind(cast.phase().as_str()).bind(cast.bounces())
        .bind(cast.target_digest().as_str()).bind(CommonsOrRoomKey::Commons.as_str()).fetch_one(pool).await?)
}

/// `None` is an explicitly authorized House-wide read, not a default for room requests.
pub async fn list_recent_casts(
    pool: &PgPool,
    room: Option<&RoomKey>,
    spell: Option<&Slug>,
    limit: i64,
) -> Result<Vec<StoredCast>, Error> {
    if !(1..=500).contains(&limit) {
        return Err(Error::Invalid("cast limit must be between 1 and 500"));
    }

    Ok(sqlx::query_as("SELECT cast_id,room,spell_id,honesty,phase,bounces,target_digest,registry_scope,created_at FROM spell_casts
        WHERE ($1::text IS NULL OR room=$1) AND ($2::text IS NULL OR spell_id=$2)
        ORDER BY created_at DESC, cast_id DESC LIMIT $3")
        .bind(room.map(RoomKey::as_str)).bind(spell.map(Slug::as_str)).bind(limit).fetch_all(pool).await?)
}

pub struct EvalRun<'a> {
    pub id: UuidLower,
    pub spell: &'a Slug,
    pub git_sha: &'a str,
    pub decision: EvalDecisionInput,
    pub evidence: &'a Map<String, Value>,
}

/// Store the decision derived by Hearth, never a caller-asserted verdict.
pub async fn record_eval_run(
    pool: &PgPool,
    scope: &CommonsOrRoomKey,
    run: &EvalRun<'_>,
) -> Result<StoredEval, Error> {
    validate_git_sha(run.git_sha)?;
    let input = &run.decision;
    if input.recall_bps > 10_000 || input.base_recall_bps > 10_000 {
        return Err(Error::Invalid("recall basis points exceed 10000"));
    }

    let verdict = evaluate_ratchet(input);
    let scorecard = serde_json::json!({
        "fidelityOk":input.fidelity_ok,"coverageOk":input.coverage_ok,"fallbackOk":input.fallback_ok,
        "trials":input.trials,"minTrials":input.min_trials,"recallBps":input.recall_bps,
        "baseRecallBps":input.base_recall_bps,"fpBps":input.fp_bps,"baseFpBps":input.base_fp_bps,
        "evidence":run.evidence
    });
    Ok(sqlx::query_as(
        "INSERT INTO spell_eval_runs (eval_id,spell_id,registry_scope,git_sha,verdict,scorecard)
        VALUES ($1,$2,$3,$4,$5,$6) RETURNING eval_id,spell_id,git_sha,verdict,scorecard,registry_scope,created_at",
    )
    .bind(run.id.into_inner())
    .bind(run.spell.as_str())
    .bind(scope.as_str())
    .bind(run.git_sha)
    .bind(verdict.as_str())
    .bind(Json(scorecard))
    .fetch_one(pool)
    .await?)
}

pub async fn latest_eval_run(
    pool: &PgPool,
    scope: &CommonsOrRoomKey,
    spell: &Slug,
    git_sha: Option<&str>,
) -> Result<Option<StoredEval>, Error> {
    if let Some(sha) = git_sha {
        validate_git_sha(sha)?;
    }

    Ok(sqlx::query_as(
        "SELECT eval_id,spell_id,git_sha,verdict,scorecard,registry_scope,created_at FROM spell_eval_runs
        WHERE spell_id=$1 AND registry_scope=$2 AND ($3::text IS NULL OR git_sha=$3)
        ORDER BY created_at DESC, eval_id DESC LIMIT 1",
    )
    .bind(spell.as_str())
    .bind(scope.as_str())
    .bind(git_sha)
    .fetch_optional(pool)
    .await?)
}

fn validate_git_sha(sha: &str) -> Result<(), Error> {
    if !(7..=40).contains(&sha.len())
        || !sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(Error::Invalid(
            "Git SHA must be 7–40 lowercase hexadecimal characters",
        ));
    }
    Ok(())
}

fn unique<T: Eq + std::hash::Hash>(values: &[T]) -> bool {
    let mut seen = HashSet::with_capacity(values.len());
    values.iter().all(|value| seen.insert(value))
}
