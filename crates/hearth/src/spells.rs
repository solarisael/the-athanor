//! Pure domain types and validation for House spells (issue #44, Layers 0 + 1).
//!
//! Portable spell definitions declare capability tiers (never provider or model
//! identifiers containing `/` or `:`). Concrete tier-to-model chains live in
//! House-scoped or room-scoped bindings, where room overrides house.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::DomainError;
use crate::room::is_safe_key;

/// The shared House scope. Every other valid scope is a room slug.
pub const HOUSE_SCOPE: &str = "house";

/// Maximum recall in basis points (100.00%).
pub const MAX_RECALL_BP: i32 = 10_000;

fn invalid(field: impl Into<String>, message: impl Into<String>) -> DomainError {
    DomainError::InvalidSpell {
        field: field.into(),
        message: message.into(),
    }
}

fn default_strict_models() -> bool {
    true
}

/// Validates a lowercase kebab-case slug (`^[a-z0-9]+(-[a-z0-9]+)*$`).
pub fn validate_slug(field: &str, value: &str) -> Result<(), DomainError> {
    if !is_safe_key(value) {
        return Err(invalid(
            field,
            format!("'{value}' must be lowercase alphanumeric words joined by single hyphens"),
        ));
    }
    Ok(())
}

/// Validates a spell or tier-chain scope: either `"house"` or a room slug.
pub fn validate_scope(scope: &str) -> Result<(), DomainError> {
    if !is_safe_key(scope) {
        return Err(invalid(
            "scope",
            format!("'{scope}' must be 'house' or a lowercase kebab-case room slug"),
        ));
    }
    Ok(())
}

/// Validates a portable capability tier slug (e.g. `swarm-cheap`, `verifier-sharp`).
///
/// Explicitly refuses raw provider/model identifiers containing `/` or `:` such as
/// `anthropic/claude-opus-4-6` or `openai-codex/gpt-5.4`.
pub fn validate_portable_tier(field: &str, tier: &str) -> Result<(), DomainError> {
    if tier.contains('/') || tier.contains(':') {
        return Err(invalid(
            field,
            format!(
                "portable spell tier '{tier}' must not hardcode a provider or model identifier; declare a capability tier slug instead"
            ),
        ));
    }
    validate_slug(field, tier)
}

/// Validates a spell version: either a positive integer (`"1"`, `"2"`) or SemVer
/// (`"0.1.0"`, `"1.2.3-rc.1+build.4"`).
pub fn validate_spell_version(version: &str) -> Result<(), DomainError> {
    if version.is_empty() {
        return Err(invalid("version", "must not be empty"));
    }
    if is_positive_integer(version) || is_valid_semver(version) {
        return Ok(());
    }
    Err(invalid(
        "version",
        format!("'{version}' must be a positive integer or valid SemVer (MAJOR.MINOR.PATCH)"),
    ))
}

fn is_positive_integer(value: &str) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && matches!(bytes[0], b'1'..=b'9')
        && bytes[1..].iter().all(|b| b.is_ascii_digit())
}

fn is_non_negative_decimal_no_leading_zero(value: &str) -> bool {
    value == "0" || is_positive_integer(value)
}

fn is_valid_semver(value: &str) -> bool {
    let (core_and_pre, build) = match value.split_once('+') {
        Some((left, right)) => (left, Some(right)),
        None => (value, None),
    };
    if let Some(build) = build {
        if build.is_empty()
            || !build
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
            || build.split('.').any(|part| part.is_empty())
        {
            return false;
        }
    }

    let (core, pre) = match core_and_pre.split_once('-') {
        Some((left, right)) => (left, Some(right)),
        None => (core_and_pre, None),
    };
    if let Some(pre) = pre {
        if pre.is_empty()
            || !pre
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
            || pre.split('.').any(|part| part.is_empty())
        {
            return false;
        }
    }

    let mut parts = core.split('.');
    let (Some(major), Some(minor), Some(patch), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    is_non_negative_decimal_no_leading_zero(major)
        && is_non_negative_decimal_no_leading_zero(minor)
        && is_non_negative_decimal_no_leading_zero(patch)
}

/// Validates a Git commit SHA: 7 to 40 lowercase hexadecimal characters.
pub fn validate_git_sha(sha: &str) -> Result<(), DomainError> {
    let len = sha.len();
    if !(7..=40).contains(&len)
        || !sha
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(invalid(
            "gitSha",
            format!("'{sha}' must be 7 to 40 lowercase hexadecimal characters"),
        ));
    }
    Ok(())
}

/// The two universal spell execution classes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SpellClass {
    MapReduce,
    StatefulWorkflow,
}

impl SpellClass {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MapReduce => "map-reduce",
            Self::StatefulWorkflow => "stateful-workflow",
        }
    }

    pub fn parse(value: &str) -> Result<Self, DomainError> {
        match value {
            "map-reduce" => Ok(Self::MapReduce),
            "stateful-workflow" => Ok(Self::StatefulWorkflow),
            other => Err(invalid(
                "class",
                format!("unknown spell class '{other}'; expected map-reduce or stateful-workflow"),
            )),
        }
    }
}

/// Deterministic proof checkers that validate typed `evidence[]`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProofChecker {
    FileQuote,
    CommandRepro,
    BrowserWalk,
    RepoDiff,
}

impl ProofChecker {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FileQuote => "file-quote",
            Self::CommandRepro => "command-repro",
            Self::BrowserWalk => "browser-walk",
            Self::RepoDiff => "repo-diff",
        }
    }

    pub fn parse(value: &str) -> Result<Self, DomainError> {
        match value {
            "file-quote" => Ok(Self::FileQuote),
            "command-repro" => Ok(Self::CommandRepro),
            "browser-walk" => Ok(Self::BrowserWalk),
            "repo-diff" => Ok(Self::RepoDiff),
            other => Err(invalid(
                "proofCheckers",
                format!(
                    "unknown proof checker '{other}'; expected file-quote, command-repro, browser-walk, or repo-diff"
                ),
            )),
        }
    }
}

/// Four-state model honesty classification for worker execution.
///
/// Ordered monotonically by severity:
/// `Primary < DisclosedFallback < Unverifiable < SilentFallback`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelHonesty {
    Primary,
    DisclosedFallback,
    Unverifiable,
    SilentFallback,
}

impl ModelHonesty {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::DisclosedFallback => "disclosed_fallback",
            Self::Unverifiable => "unverifiable",
            Self::SilentFallback => "silent_fallback",
        }
    }

    pub fn parse(value: &str) -> Result<Self, DomainError> {
        match value {
            "primary" => Ok(Self::Primary),
            "disclosed_fallback" => Ok(Self::DisclosedFallback),
            "unverifiable" => Ok(Self::Unverifiable),
            "silent_fallback" => Ok(Self::SilentFallback),
            other => Err(invalid(
                "modelHonesty",
                format!(
                    "unknown model honesty '{other}'; expected primary, disclosed_fallback, unverifiable, or silent_fallback"
                ),
            )),
        }
    }

    const fn severity(self) -> u8 {
        match self {
            Self::Primary => 0,
            Self::DisclosedFallback => 1,
            Self::Unverifiable => 2,
            Self::SilentFallback => 3,
        }
    }

    /// Monotone join across workers in one cast. Once `SilentFallback`, never clears.
    pub const fn combine(self, other: Self) -> Self {
        combine_honesty(self, other)
    }
}

/// Monotone lattice join for [`ModelHonesty`].
///
/// `Primary < DisclosedFallback < Unverifiable < SilentFallback`.
/// Once `SilentFallback` is observed, later `Primary` (or any other) observations
/// never clear it.
pub const fn combine_honesty(a: ModelHonesty, b: ModelHonesty) -> ModelHonesty {
    if a.severity() >= b.severity() { a } else { b }
}

/// Four-way spell cast outcome.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CastOutcome {
    Delivered,
    Degraded,
    Retry,
    Refused,
}

impl CastOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Delivered => "delivered",
            Self::Degraded => "degraded",
            Self::Retry => "retry",
            Self::Refused => "refused",
        }
    }

    pub fn parse(value: &str) -> Result<Self, DomainError> {
        match value {
            "delivered" => Ok(Self::Delivered),
            "degraded" => Ok(Self::Degraded),
            "retry" => Ok(Self::Retry),
            "refused" => Ok(Self::Refused),
            other => Err(invalid(
                "outcome",
                format!(
                    "unknown cast outcome '{other}'; expected delivered, degraded, retry, or refused"
                ),
            )),
        }
    }
}

/// Four-way eval gate verdict.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvalVerdict {
    Allow,
    RetryEval,
    Escalate,
    Block,
}

impl EvalVerdict {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::RetryEval => "retry_eval",
            Self::Escalate => "escalate",
            Self::Block => "block",
        }
    }

    pub fn parse(value: &str) -> Result<Self, DomainError> {
        match value {
            "allow" => Ok(Self::Allow),
            "retry_eval" => Ok(Self::RetryEval),
            "escalate" => Ok(Self::Escalate),
            "block" => Ok(Self::Block),
            other => Err(invalid(
                "verdict",
                format!(
                    "unknown eval verdict '{other}'; expected allow, retry_eval, escalate, or block"
                ),
            )),
        }
    }
}

/// A portable worker role declared by a spell.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SpellRole {
    pub tier: String,
    pub tools: Vec<String>,
    pub prompt_file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_findings_per_target: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Portable spell definition (Layer 0 contract).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SpellDefinition {
    pub id: String,
    pub version: String,
    pub class: SpellClass,
    pub purpose: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs_schema: Option<Value>,
    pub roles: BTreeMap<String, SpellRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_schema: Option<Value>,
    pub proof_checkers: Vec<ProofChecker>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eval_suite: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    pub bounce_cap: u32,
}

impl SpellDefinition {
    pub fn validate(&self) -> Result<(), DomainError> {
        validate_slug("id", &self.id)?;
        validate_spell_version(&self.version)?;
        if self.purpose.trim().is_empty() {
            return Err(invalid("purpose", "must not be empty"));
        }
        if let Some(sha) = self.git_sha.as_deref() {
            validate_git_sha(sha)?;
        }
        if let Some(schema) = self.inputs_schema.as_ref() {
            if !schema.is_object() {
                return Err(invalid("inputsSchema", "must be a JSON object"));
            }
        }
        if let Some(schema) = self.report_schema.as_ref() {
            if !schema.is_object() {
                return Err(invalid("reportSchema", "must be a JSON object"));
            }
        }
        if self.roles.is_empty() {
            return Err(invalid(
                "roles",
                "spell must declare at least one worker role",
            ));
        }
        for alias in &self.aliases {
            validate_slug("aliases", alias)?;
        }

        for (name, role) in &self.roles {
            validate_slug("roles.name", name)?;
            validate_portable_tier("roles.tier", &role.tier)?;

            if role.prompt_file.trim().is_empty() {
                return Err(invalid("roles.promptFile", "must not be blank"));
            }
            if role.tools.iter().any(|tool| tool.trim().is_empty()) {
                return Err(invalid("roles.tools", "tool names must not be blank"));
            }
            if let Some(desc) = role.description.as_deref() {
                if desc.trim().is_empty() {
                    return Err(invalid("roles.description", "must not be blank"));
                }
            }
        }
        if self.proof_checkers.is_empty() {
            return Err(invalid(
                "proofCheckers",
                "spell must declare at least one deterministic proof checker",
            ));
        }
        let mut seen_checkers = HashSet::with_capacity(self.proof_checkers.len());
        for checker in &self.proof_checkers {
            if !seen_checkers.insert(*checker) {
                return Err(invalid(
                    "proofCheckers",
                    format!("duplicate proof checker '{}'", checker.as_str()),
                ));
            }
        }
        if let Some(suite) = self.eval_suite.as_deref() {
            let trimmed = suite.trim();
            if trimmed.is_empty() || trimmed != suite || trimmed.contains("..") {
                return Err(invalid(
                    "evalSuite",
                    "must be a trimmed non-empty relative suite path without '..'",
                ));
            }
        }
        Ok(())
    }
}

/// House or room binding mapping a portable capability tier to an ordered list
/// of concrete harness model identifiers.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct TierChain {
    pub tier: String,
    pub scope: String,
    pub chain: Vec<String>,
    #[serde(default = "default_strict_models")]
    pub strict_models: bool,
}

impl TierChain {
    pub fn validate(&self) -> Result<(), DomainError> {
        validate_portable_tier("tier", &self.tier)?;
        validate_scope(&self.scope)?;
        if self.chain.is_empty() {
            return Err(invalid(
                "chain",
                "tier chain must contain at least one model identifier",
            ));
        }
        let mut seen = HashSet::with_capacity(self.chain.len());
        for model in &self.chain {
            if model.is_empty()
                || model.trim() != model
                || model
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control())
            {
                return Err(invalid(
                    "chain",
                    format!("model identifier '{model}' must be non-empty without whitespace or control characters"),
                ));
            }
            if !seen.insert(model.as_str()) {
                return Err(invalid(
                    "chain",
                    format!("duplicate model identifier '{model}' in tier chain"),
                ));
            }
        }
        Ok(())
    }
}

/// Resolves one portable tier for `room`, giving `room` precedence over `"house"`.
pub fn resolve_tier_chain<'a>(
    room: &str,
    tier: &str,
    chains: &'a [TierChain],
) -> Result<Option<&'a TierChain>, DomainError> {
    validate_scope(room)?;
    validate_portable_tier("tier", tier)?;

    let mut house_match: Option<&'a TierChain> = None;
    let mut room_match: Option<&'a TierChain> = None;

    for candidate in chains {
        if candidate.tier != tier {
            continue;
        }
        if candidate.scope == room {
            candidate.validate()?;
            room_match = Some(candidate);
        } else if candidate.scope == HOUSE_SCOPE {
            candidate.validate()?;
            house_match = Some(candidate);
        }
    }

    Ok(room_match.or(house_match))
}

/// Resolves all effective tier chains for `room`, overlaying room chains over house chains.
pub fn resolve_tier_chains(
    room: &str,
    chains: &[TierChain],
) -> Result<BTreeMap<String, TierChain>, DomainError> {
    validate_scope(room)?;

    let mut resolved = BTreeMap::new();
    for candidate in chains.iter().filter(|c| c.scope == HOUSE_SCOPE) {
        candidate.validate()?;
        resolved.insert(candidate.tier.clone(), candidate.clone());
    }
    if room != HOUSE_SCOPE {
        for candidate in chains.iter().filter(|c| c.scope == room) {
            candidate.validate()?;
            resolved.insert(candidate.tier.clone(), candidate.clone());
        }
    }
    Ok(resolved)
}

/// Input contract for recording a durable spell cast receipt in `spell_casts`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SpellCastInput {
    pub cast_id: String,
    pub spell_id: String,
    pub spell_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_sha: Option<String>,
    pub room: String,
    pub harness: String,
    pub outcome: CastOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub model_honesty: ModelHonesty,
    pub manifest_count: i32,
    pub covered_count: i32,
    pub not_covered_count: i32,
    #[serde(default)]
    pub bounces: i32,
    pub receipt: Value,
}

impl SpellCastInput {
    pub fn validate(&self) -> Result<(), DomainError> {
        if self.cast_id.is_empty()
            || self.cast_id.trim() != self.cast_id
            || self.cast_id.chars().any(|c| c.is_control())
        {
            return Err(invalid("castId", "must be a trimmed non-empty identifier"));
        }
        validate_slug("spellId", &self.spell_id)?;
        validate_spell_version(&self.spell_version)?;
        if let Some(sha) = self.git_sha.as_deref() {
            validate_git_sha(sha)?;
        }
        validate_scope(&self.room)?;
        if self.harness.trim().is_empty() || self.harness.trim() != self.harness {
            return Err(invalid("harness", "must be a trimmed non-empty harness name"));
        }
        if let Some(reason) = self.reason.as_deref() {
            if reason.trim().is_empty() {
                return Err(invalid("reason", "must not be blank when supplied"));
            }
        }
        if self.manifest_count < 0 {
            return Err(invalid("manifestCount", "must be non-negative"));
        }
        if self.covered_count < 0 {
            return Err(invalid("coveredCount", "must be non-negative"));
        }
        if self.not_covered_count < 0 {
            return Err(invalid("notCoveredCount", "must be non-negative"));
        }
        let accounted = self
            .covered_count
            .checked_add(self.not_covered_count)
            .ok_or_else(|| invalid("coveredCount", "coverage counts overflow"))?;
        if accounted > self.manifest_count {
            return Err(invalid(
                "coveredCount",
                "coveredCount + notCoveredCount must not exceed manifestCount",
            ));
        }
        if self.bounces < 0 {
            return Err(invalid("bounces", "must be non-negative"));
        }
        if !self.receipt.is_object() {
            return Err(invalid("receipt", "must be a JSON object"));
        }

        // Formal laws from laws/spell_gate/LAWS.bend.
        if self.model_honesty == ModelHonesty::SilentFallback
            && self.outcome != CastOutcome::Refused
        {
            return Err(invalid(
                "outcome",
                "a cast tainted by silent_fallback must be refused",
            ));
        }
        if self.outcome == CastOutcome::Delivered {
            if self.manifest_count == 0
                || self.covered_count != self.manifest_count
                || self.not_covered_count != 0
                || self.model_honesty != ModelHonesty::Primary
            {
                return Err(invalid(
                    "outcome",
                    "delivered requires manifestCount > 0, full coverage with 0 notCovered, and primary model honesty",
                ));
            }
        }
        if self.outcome == CastOutcome::Degraded {
            if self.manifest_count == 0 || accounted != self.manifest_count {
                return Err(invalid(
                    "outcome",
                    "degraded requires manifestCount > 0 and coveredCount + notCoveredCount == manifestCount",
                ));
            }
            if self.not_covered_count == 0 && self.model_honesty == ModelHonesty::Primary {
                return Err(invalid(
                    "outcome",
                    "degraded requires uncovered targets or non-primary model honesty",
                ));
            }
        }

        let reason = self.reason.as_deref();
        let valid_reason = match self.outcome {
            CastOutcome::Delivered => reason.is_none(),
            CastOutcome::Degraded => true,
            CastOutcome::Retry => matches!(reason, Some("RetryCoverage" | "RetryQuotes" | "RetryVerify")),
            CastOutcome::Refused => matches!(
                reason,
                Some("RSilentFallback" | "RUnverifiable" | "REmptyManifest" | "RBounceLimit")
            ),
        };

        if !valid_reason {
            return Err(invalid("reason", "reason is not canonical for this outcome"));
        }
        if self.model_honesty == ModelHonesty::SilentFallback && reason != Some("RSilentFallback")
        {
            return Err(invalid(
                "reason",
                "silent_fallback honesty requires refused outcome with silent_fallback reason",
            ));
        }
        Ok(())
    }
}

/// Input contract for recording a dated eval scorecard in `spell_eval_runs`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SpellEvalRunInput {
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
}

impl SpellEvalRunInput {
    pub fn validate(&self) -> Result<(), DomainError> {
        if self.eval_id.is_empty()
            || self.eval_id.trim() != self.eval_id
            || self.eval_id.chars().any(|c| c.is_control())
        {
            return Err(invalid("evalId", "must be a trimmed non-empty identifier"));
        }
        validate_slug("spellId", &self.spell_id)?;
        validate_spell_version(&self.spell_version)?;
        validate_git_sha(&self.git_sha)?;
        if self.trials < 0 {
            return Err(invalid("trials", "must be non-negative"));
        }
        if !(0..=MAX_RECALL_BP).contains(&self.recall_bp) {
            return Err(invalid(
                "recallBp",
                format!("must be in basis points range 0..={MAX_RECALL_BP}"),
            ));
        }
        if self.false_findings < 0 {
            return Err(invalid("falseFindings", "must be non-negative"));
        }
        if !(self.fidelity_ok && self.coverage_ok && self.fallback_ok)
            && self.verdict != EvalVerdict::Block
        {
            return Err(invalid(
                "verdict",
                "any failed hard deterministic check (fidelity, coverage, fallback) must produce verdict 'block'",
            ));
        }
        if self.verdict == EvalVerdict::Allow && self.trials == 0 {
            return Err(invalid("trials", "allow requires at least one trial"));
        }
        if !self.scorecard.is_object() {
            return Err(invalid("scorecard", "must be a JSON object"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_spell() -> SpellDefinition {
        serde_json::from_str(include_str!("../../../spells/locust-swarm/spell.json")).unwrap()
    }

    fn sample_cast() -> SpellCastInput {
        SpellCastInput {
            cast_id: "cast-001".into(),
            spell_id: "locust-swarm".into(),
            spell_version: "1.0.0".into(),
            git_sha: Some("293510a".into()),
            room: "tuner".into(),
            harness: "omp".into(),
            outcome: CastOutcome::Delivered,
            reason: None,
            model_honesty: ModelHonesty::Primary,
            manifest_count: 10,
            covered_count: 10,
            not_covered_count: 0,
            bounces: 0,
            receipt: json!({"run": {"harness": "omp"}}),
        }
    }

    fn sample_eval() -> SpellEvalRunInput {
        SpellEvalRunInput {
            eval_id: "eval-001".into(),
            spell_id: "locust-swarm".into(),
            spell_version: "1.0.0".into(),
            git_sha: "293510a9f0c1".into(),
            verdict: EvalVerdict::Allow,
            trials: 5,
            recall_bp: 9250,
            false_findings: 0,
            fidelity_ok: true,
            coverage_ok: true,
            fallback_ok: true,
            scorecard: json!({"cases": 10}),
        }
    }

    #[test]
    fn real_locust_swarm_spell_definition_matches_hearth_schema() {
        let spell: SpellDefinition =
            serde_json::from_str(include_str!("../../../spells/locust-swarm/spell.json"))
                .expect("locust-swarm spell.json must deserialize");
        assert!(spell.validate().is_ok());
    }

    #[test]
    fn valid_spell_definition_and_integer_version_pass() {
        let mut spell = sample_spell();
        assert!(spell.validate().is_ok());

        spell.version = "2".into();
        spell.git_sha = None;
        assert!(spell.validate().is_ok());

        spell.version = "0.1.0-rc.1+sha.abc".into();
        spell.git_sha = Some("0123456789abcdef0123456789abcdef01234567".into());
        assert!(spell.validate().is_ok());
    }

    #[test]
    fn portable_spell_refuses_provider_or_model_ids_in_role_tiers() {
        for leaked in [
            "anthropic/claude-opus-4-6",
            "openai-codex/gpt-5.4",
            "google/gemini-2.5-pro",
            "openai:gpt-5",
        ] {
            let mut spell = sample_spell();
            spell.roles.get_mut("scout").unwrap().tier = leaked.into();
            let err = spell.validate().unwrap_err();
            assert!(
                err.to_string().contains("provider or model"),
                "expected provider/model refusal for {leaked}, got: {err}"
            );
        }
    }

    #[test]
    fn spell_definition_rejects_invalid_fields() {
        // Invalid slug id
        let mut bad = sample_spell();
        bad.id = "Locust_Swarm".into();
        assert!(bad.validate().is_err());

        // Invalid versions
        for version in ["", "0", "01", "v1.0.0", "1.0", "1.0.0-", "1.0.0+"] {
            let mut bad = sample_spell();
            bad.version = version.into();
            assert!(bad.validate().is_err(), "version '{version}' must fail");
        }

        // Invalid git_sha
        for sha in [
            "123456",
            "293510A",
            "zzzzzzz",
            "0123456789abcdef0123456789abcdef012345678",
        ] {
            let mut bad = sample_spell();
            bad.git_sha = Some(sha.into());
            assert!(bad.validate().is_err(), "git_sha '{sha}' must fail");
        }

        // Empty roles
        let mut bad = sample_spell();
        bad.roles.clear();
        assert!(bad.validate().is_err());

        let mut bad = sample_spell();
        let scout = bad.roles.remove("scout").unwrap();
        bad.roles.insert("invalid role".into(), scout);
        assert!(bad.validate().is_err());

        // Empty proof checkers
        let mut bad = sample_spell();
        bad.proof_checkers.clear();
        assert!(bad.validate().is_err());

        // Duplicate proof checkers
        let mut bad = sample_spell();
        bad.proof_checkers.push(ProofChecker::FileQuote);
        assert!(bad.validate().is_err());

        // Non-object schemas
        let mut bad = sample_spell();
        bad.inputs_schema = Some(json!(["not-an-object"]));
        assert!(bad.validate().is_err());
    }

    #[test]
    fn cast_and_eval_laws_reject_invalid_zero_trial_and_reason_states() {
        let mut cast = sample_cast();
        cast.reason = Some("RBounceLimit".into());
        assert!(cast.validate().is_err());

        cast.outcome = CastOutcome::Retry;
        cast.reason = None;
        assert!(cast.validate().is_err());
        cast.reason = Some("RetryQuotes".into());
        assert!(cast.validate().is_ok());

        cast.outcome = CastOutcome::Refused;
        assert!(cast.validate().is_err());
        cast.reason = None;
        assert!(cast.validate().is_err());
        cast.reason = Some("RUnverifiable".into());
        cast.model_honesty = ModelHonesty::SilentFallback;
        assert!(cast.validate().is_err());
        cast.reason = Some("RSilentFallback".into());
        assert!(cast.validate().is_ok());

        cast.outcome = CastOutcome::Degraded;
        cast.manifest_count = 10;
        cast.covered_count = 10;
        cast.not_covered_count = 0;
        cast.model_honesty = ModelHonesty::Primary;
        cast.reason = None;
        assert!(cast.validate().is_err());

        cast.covered_count = 0;
        cast.not_covered_count = 10;
        assert!(cast.validate().is_ok());

        let mut eval = sample_eval();
        eval.trials = 0;
        assert!(eval.validate().is_err());
    }

    #[test]
    fn serde_denies_unknown_fields_and_invalid_enums() {
        let unknown_field = json!({
            "id": "locust-swarm",
            "version": "1.0.0",
            "class": "map-reduce",
            "purpose": "scan",
            "roles": {"scout": {"tier": "swarm-cheap", "tools": ["read"], "promptFile": "scout.md"}},
            "bounceCap": 1,
            "proofCheckers": ["file-quote"],
            "rogueField": true
        });
        assert!(serde_json::from_value::<SpellDefinition>(unknown_field).is_err());

        let bad_tier_chain = json!({
            "tier": "swarm-cheap",
            "scope": "house",
            "chain": ["anthropic/claude-haiku-4-5"],
            "extra": 1
        });
        assert!(serde_json::from_value::<TierChain>(bad_tier_chain).is_err());

        assert!(CastOutcome::parse("spotless").is_err());
        assert!(ModelHonesty::parse("silent-fallback").is_err());
        assert!(EvalVerdict::parse("ship").is_err());
        assert!(SpellClass::parse("batch").is_err());
        assert!(ProofChecker::parse("grep").is_err());
    }

    #[test]
    fn combine_honesty_is_monotone_and_silent_fallback_is_sticky() {
        use ModelHonesty::*;

        let all = [Primary, DisclosedFallback, Unverifiable, SilentFallback];
        for h in all {
            assert_eq!(combine_honesty(SilentFallback, h), SilentFallback);
            assert_eq!(combine_honesty(h, SilentFallback), SilentFallback);
            assert_eq!(combine_honesty(Primary, h), h);
            assert_eq!(combine_honesty(h, Primary), h);
            assert_eq!(combine_honesty(h, h), h);
        }
        assert_eq!(
            combine_honesty(DisclosedFallback, Unverifiable),
            Unverifiable
        );
        assert_eq!(
            combine_honesty(Unverifiable, DisclosedFallback),
            Unverifiable
        );
    }

    #[test]
    fn tier_chain_validation_and_room_over_house_resolution() {
        let house_cheap = TierChain {
            tier: "swarm-cheap".into(),
            scope: HOUSE_SCOPE.into(),
            chain: vec![
                "openai-codex/gpt-5.4-mini".into(),
                "anthropic/claude-haiku-4-5".into(),
            ],
            strict_models: true,
        };
        let room_cheap = TierChain {
            tier: "swarm-cheap".into(),
            scope: "tuner".into(),
            chain: vec!["google/gemini-2.5-flash".into()],
            strict_models: false,
        };
        let house_verifier = TierChain {
            tier: "verifier-sharp".into(),
            scope: HOUSE_SCOPE.into(),
            chain: vec!["anthropic/claude-opus-4-6".into()],
            strict_models: true,
        };

        let all = vec![
            house_cheap.clone(),
            room_cheap.clone(),
            house_verifier.clone(),
        ];

        assert_eq!(
            resolve_tier_chain("tuner", "swarm-cheap", &all).unwrap(),
            Some(&room_cheap)
        );
        assert_eq!(
            resolve_tier_chain("tuner", "verifier-sharp", &all).unwrap(),
            Some(&house_verifier)
        );
        assert_eq!(
            resolve_tier_chain("kodo", "swarm-cheap", &all).unwrap(),
            Some(&house_cheap)
        );
        assert_eq!(
            resolve_tier_chain("kodo", "shepherd-bash", &all).unwrap(),
            None
        );

        let effective = resolve_tier_chains("tuner", &all).unwrap();
        assert_eq!(effective.len(), 2);
        assert_eq!(effective["swarm-cheap"], room_cheap);
        assert_eq!(effective["verifier-sharp"], house_verifier);
    }

    #[test]
    fn tier_chain_rejects_empty_duplicate_provider_tier_and_invalid_scope() {
        // Empty model chain
        let empty = TierChain {
            tier: "swarm-cheap".into(),
            scope: HOUSE_SCOPE.into(),
            chain: vec![],
            strict_models: true,
        };
        assert!(empty.validate().is_err());

        // Duplicate model in chain
        let dup = TierChain {
            tier: "swarm-cheap".into(),
            scope: HOUSE_SCOPE.into(),
            chain: vec![
                "anthropic/claude-haiku-4-5".into(),
                "anthropic/claude-haiku-4-5".into(),
            ],
            strict_models: true,
        };
        assert!(dup.validate().is_err());

        // Provider string leaked into tier slug
        let leaked_tier = TierChain {
            tier: "anthropic/claude-haiku-4-5".into(),
            scope: HOUSE_SCOPE.into(),
            chain: vec!["anthropic/claude-haiku-4-5".into()],
            strict_models: true,
        };
        assert!(leaked_tier.validate().is_err());

        // Invalid scopes
        for scope in ["", "House", "tuner_1", "room/sub", "-bad", "a--b"] {
            let bad = TierChain {
                tier: "swarm-cheap".into(),
                scope: scope.into(),
                chain: vec!["anthropic/claude-haiku-4-5".into()],
                strict_models: true,
            };
            assert!(bad.validate().is_err(), "scope '{scope}' must fail");
        }
    }

    #[test]
    fn cast_and_eval_validation_enforce_gatekeeper_laws() {
        assert!(sample_cast().validate().is_ok());
        assert!(sample_eval().validate().is_ok());

        // Silent fallback cannot deliver, degrade, or retry
        for bad_outcome in [
            CastOutcome::Delivered,
            CastOutcome::Degraded,
            CastOutcome::Retry,
        ] {
            let mut cast = sample_cast();
            cast.model_honesty = ModelHonesty::SilentFallback;
            cast.outcome = bad_outcome;
            assert!(cast.validate().is_err());
        }

        // Silent fallback refused is valid
        let mut refused = sample_cast();
        refused.model_honesty = ModelHonesty::SilentFallback;
        refused.outcome = CastOutcome::Refused;
        refused.reason = Some("RSilentFallback".into());
        assert!(refused.validate().is_ok());

        // Delivered forbids not_covered > 0 or DisclosedFallback or empty manifest
        let mut partial = sample_cast();
        partial.covered_count = 9;
        partial.not_covered_count = 1;
        assert!(partial.validate().is_err());
        partial.outcome = CastOutcome::Degraded;
        assert!(partial.validate().is_ok());

        let mut fallback_delivered = sample_cast();
        fallback_delivered.model_honesty = ModelHonesty::DisclosedFallback;
        assert!(fallback_delivered.validate().is_err());

        // Eval with failed hard check must Block
        let mut bad_eval = sample_eval();
        bad_eval.fidelity_ok = false;
        assert!(bad_eval.validate().is_err());
        bad_eval.verdict = EvalVerdict::Block;
        assert!(bad_eval.validate().is_ok());

        // Recall basis points out of range
        let mut bad_recall = sample_eval();
        bad_recall.recall_bp = 10_001;
        assert!(bad_recall.validate().is_err());
    }
}
