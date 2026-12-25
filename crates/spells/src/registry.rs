use crate::{Error, SpellDefinition, StoredSpell, StoredTierChain, validate_git_sha};
use hearth_ids::{CommonsOrRoomKey, Slug};
use sqlx::{PgPool, types::Json};
use std::collections::HashSet;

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
    if !valid_version(definition.version.as_str()) {
        return Err(Error::Invalid(
            "spell version must be a positive integer or SemVer",
        ));
    }
    if !unique(&definition.proof_checkers) {
        return Err(Error::Invalid("duplicate proof checker"));
    }
    if let Some(sha) = &definition.git_sha {
        validate_git_sha(sha)?;
    }
    if let Some(suite) = &definition.eval_suite {
        validate_relative_path(suite.as_str())?;
    }
    for role in definition.roles.values() {
        validate_relative_path(role.prompt_file.as_str())?;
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
    Ok(
        sqlx::query_as("SELECT * FROM effective_spells($1) ORDER BY spell_id")
            .bind(scope.as_str())
            .fetch_all(pool)
            .await?,
    )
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
    Ok(
        sqlx::query_as("SELECT * FROM effective_spell_tiers($1) ORDER BY tier")
            .bind(scope.as_str())
            .fetch_all(pool)
            .await?,
    )
}

fn valid_version(version: &str) -> bool {
    let decimal = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    let number = |s: &str| decimal(s) && (s == "0" || !s.starts_with('0'));

    if number(version) {
        return version != "0";
    }

    let (release, build) = version.split_once('+').unzip();
    let release = release.unwrap_or(version);
    let (core, pre) = release.split_once('-').unzip();
    let core = core.unwrap_or(release);

    core.split('.').count() == 3
        && core.split('.').all(number)
        && build.is_none_or(valid_identifiers)
        && pre.is_none_or(|value| {
            valid_identifiers(value) && value.split('.').all(|s| !decimal(s) || number(s))
        })
}

fn valid_identifiers(value: &str) -> bool {
    value.split('.').all(|part| {
        !part.is_empty() && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
    })
}

fn validate_relative_path(path: &str) -> Result<(), Error> {
    if path.contains(':')
        || path
            .split(['/', '\\'])
            .any(|part| matches!(part, "" | "." | ".."))
    {
        return Err(Error::Invalid(
            "spell paths must stay relative to the spell directory",
        ));
    }

    Ok(())
}

fn unique<T: Eq + std::hash::Hash>(values: &[T]) -> bool {
    let mut seen = HashSet::with_capacity(values.len());
    values.iter().all(|value| seen.insert(value))
}
