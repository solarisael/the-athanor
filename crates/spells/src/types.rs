use hearth::machines::spells::{CastDecision, EvalDecisionInput, VerifierStatus};
use hearth_ids::{Slug, UuidLower};
use protocol::commands::magic;
pub use protocol::commands::magic::{ProofChecker, SpellClass, SpellRole};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sqlx::types::{
    Json, Uuid,
    chrono::{DateTime, Utc},
};

pub type SpellDefinition = magic::SpellDefinition<Map<String, Value>>;
pub type EvalScorecard<E = Map<String, Value>> = magic::EvalScorecard<E>;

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
