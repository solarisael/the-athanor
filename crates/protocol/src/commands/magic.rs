//! Spell registry, tier bindings, cast receipts, and eval ratchet wire types.
//! Open-ended JSON objects (schemas, eval evidence) cross the wire as JSON text.
use super::CastEvidence;
use hearth::machines::spells::{CastDecision, CastPhase, EvalVerdict, ModelHonesty};
use hearth_ids::{
    CommonsOrRoomKey, NonEmptyText, Rfc3339Timestamp, RoomKey, Sha256Hex, Slug, UuidLower,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, num::NonZeroU16};

/// Text of one JSON object supplied by the caller.
pub type JsonText = NonEmptyText<65_536>;

/// `Room` is the authenticated room, so a caller can never name another one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    #[default]
    Room,
    House,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    /// Writes accept only room scope. Reads in room scope resolve room over House,
    /// disabled overrides included.
    SpellList {
        #[serde(default)]
        scope: Scope,
    },
    SpellUpsert {
        #[serde(default)]
        scope: Scope,
        definition: SpellDefinition<JsonText>,
        enabled: bool,
    },
    /// House scope covers every room bound to the caller's operator.
    SpellCastsList {
        #[serde(default)]
        scope: Scope,
        spell_id: Option<Slug>,
        limit: NonZeroU16,
    },
    SpellTierChainsList {
        #[serde(default)]
        scope: Scope,
    },
    SpellTierChainUpsert {
        #[serde(default)]
        scope: Scope,
        tier: Slug,
        chain: Vec<String>,
        strict_models: bool,
    },
    /// Hearth derives the verdict; there is no field to assert one.
    SpellEvalRecord {
        #[serde(default)]
        scope: Scope,
        eval_id: UuidLower,
        spell_id: Slug,
        git_sha: NonEmptyText<40>,
        scorecard: EvalScorecard<JsonText>,
    },
    /// Reads the exact registry scope; a room never inherits a House verdict.
    SpellEvalLatest {
        #[serde(default)]
        scope: Scope,
        spell_id: Slug,
        git_sha: Option<NonEmptyText<40>>,
    },
}

impl Command {
    pub const fn receipt_operation(&self) -> Option<&'static str> {
        match self {
            Self::SpellUpsert { .. } => Some("spell_upsert"),
            Self::SpellTierChainUpsert { .. } => Some("spell_tier_chain_upsert"),
            Self::SpellEvalRecord { .. } => Some("spell_eval_record"),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Reply {
    SpellList { spells: Vec<Spell> },
    SpellUpsert { spell: Spell },
    SpellCastsList { casts: Vec<Cast> },
    SpellTierChainsList { chains: Vec<TierChain> },
    SpellTierChainUpsert { chain: TierChain },
    SpellEvalRecord { eval: Eval },
    SpellEvalLatest { eval: Option<Eval> },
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SpellRole {
    pub tier: Slug,
    pub tools: Vec<NonEmptyText<128>>,
    pub prompt_file: NonEmptyText<1024>,
    pub unit: Option<NonEmptyText<128>>,
    pub max_findings_per_target: Option<u32>,
    pub description: Option<NonEmptyText<4096>>,
}

/// The `spell.json` document. `S` is JSON text on the wire and an object in the registry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SpellDefinition<S> {
    pub id: Slug,
    pub version: NonEmptyText<128>,
    pub class: SpellClass,
    pub purpose: NonEmptyText<4096>,
    pub git_sha: Option<String>,
    pub inputs_schema: Option<S>,
    pub roles: BTreeMap<Slug, SpellRole>,
    pub report_schema: Option<S>,
    pub proof_checkers: Vec<ProofChecker>,
    pub eval_suite: Option<NonEmptyText<1024>>,
    #[serde(default)]
    pub aliases: Vec<Slug>,
    pub bounce_cap: u32,
}

impl<S> SpellDefinition<S> {
    pub fn try_map_schemas<T, E>(
        self,
        convert: impl Fn(S) -> Result<T, E>,
    ) -> Result<SpellDefinition<T>, E> {
        Ok(SpellDefinition {
            id: self.id,
            version: self.version,
            class: self.class,
            purpose: self.purpose,
            git_sha: self.git_sha,
            inputs_schema: self.inputs_schema.map(&convert).transpose()?,
            roles: self.roles,
            report_schema: self.report_schema.map(&convert).transpose()?,
            proof_checkers: self.proof_checkers,
            eval_suite: self.eval_suite,
            aliases: self.aliases,
            bounce_cap: self.bounce_cap,
        })
    }
}

/// Ratchet inputs in basis points. `E` is JSON text on the wire and an object in the ledger.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EvalScorecard<E> {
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spell {
    pub scope: CommonsOrRoomKey,
    pub enabled: bool,
    pub definition: SpellDefinition<String>,
    pub updated_at: Rfc3339Timestamp,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TierChain {
    pub scope: CommonsOrRoomKey,
    pub tier: Slug,
    pub chain: Vec<String>,
    pub strict_models: bool,
    pub updated_at: Rfc3339Timestamp,
}

/// The registry policy in force when the cast was judged.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CastPolicy {
    pub registry_scope: CommonsOrRoomKey,
    pub spell_version: String,
    pub git_sha: Option<String>,
    pub max_bounces: i64,
    pub strict_models: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cast {
    pub cast_id: UuidLower,
    pub room: RoomKey,
    pub spell_id: Slug,
    pub honesty: ModelHonesty,
    pub phase: CastPhase,
    pub bounces: i32,
    pub target_digest: Sha256Hex,
    pub policy: CastPolicy,
    pub evidence: CastEvidence,
    pub decision: CastDecision,
    pub created_at: Rfc3339Timestamp,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Eval {
    pub eval_id: UuidLower,
    pub registry_scope: CommonsOrRoomKey,
    pub spell_id: Slug,
    pub git_sha: String,
    pub verdict: EvalVerdict,
    pub scorecard: EvalScorecard<String>,
    pub created_at: Rfc3339Timestamp,
}
