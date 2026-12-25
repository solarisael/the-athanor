use hearth::machines::spells::{CastDecision, EvalDecisionInput, VerifierStatus};
use hearth_ids::{NonEmptyText, Slug, UuidLower};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sqlx::types::{
    Json, Uuid,
    chrono::{DateTime, Utc},
};
use std::collections::BTreeMap;

#[derive(Debug)]
pub enum Error {
    InactiveSpirit,
    SpellDisabled,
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
            Self::InactiveSpirit => f.write_str("the room has no active spirit"),
            Self::SpellDisabled => f.write_str("spell is disabled in this room"),
            Self::Invalid(message) => f.write_str(message),
            Self::Database(_) => f.write_str("spell storage operation failed"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Invalid(_) | Self::SpellDisabled | Self::InactiveSpirit => None,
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
    pub receipt: Json<CastReceipt>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, sqlx::FromRow)]
pub struct StoredEval {
    pub eval_id: Uuid,
    pub registry_scope: String,
    pub spell_id: String,
    pub git_sha: String,
    pub verdict: String,
    pub scorecard: Json<EvalScorecard>,
    pub created_at: DateTime<Utc>,
}

/// Observations supplied by the runner, not authority over the delivery policy.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CastEvidence {
    pub manifest_targets: u32,
    pub covered: u32,
    pub not_covered: u32,
    pub findings: u32,
    pub bad_quotes: u32,
    pub verifier: VerifierStatus,
}

#[derive(Debug, Serialize, Deserialize, sqlx::FromRow)]
pub struct CastPolicy {
    pub registry_scope: String,
    pub spell_version: String,
    pub git_sha: Option<String>,
    pub enabled: bool,
    pub max_bounces: i64,
    pub strict_models: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CastReceipt {
    pub policy: CastPolicy,
    pub evidence: CastEvidence,
    pub decision: CastDecision,
}

pub struct EvalRun<'a> {
    pub id: UuidLower,
    pub spell: &'a Slug,
    pub git_sha: &'a str,
    pub decision: EvalDecisionInput,
    pub evidence: &'a Map<String, Value>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EvalScorecard<E = Map<String, Value>> {
    pub fidelity_ok: bool,
    pub coverage_ok: bool,
    pub fallback_ok: bool,
    pub trials: u32,
    pub min_trials: u32,
    pub recall_bps: u32,
    pub base_recall_bps: u32,
    pub fp_bps: u32,
    pub base_fp_bps: u32,
    pub evidence: E,
}
