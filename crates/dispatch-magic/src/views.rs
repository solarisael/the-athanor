//! Stored rows become typed wire values; a row that no longer parses is a storage failure.
use crate::F;
use dispatch_context::storage;
use hearth::StateAtom;
use hearth_ids::{CommonsOrRoomKey, Rfc3339Timestamp, RoomKey, Sha256Hex, Slug, UuidLower};
use protocol::{CastEvidence, commands::magic};

pub(crate) fn all<Row, View>(rows: Vec<Row>, view: fn(Row) -> F<View>) -> F<Vec<View>> {
    rows.into_iter().map(view).collect()
}

pub(crate) fn spell(row: spells::StoredSpell) -> F<magic::Spell> {
    let definition = row
        .definition
        .0
        .try_map_schemas(|schema| serde_json::to_string(&schema))
        .map_err(storage)?;

    Ok(magic::Spell {
        scope: CommonsOrRoomKey::parse(row.scope).map_err(storage)?,
        enabled: row.enabled,
        definition,
        updated_at: Rfc3339Timestamp::from_utc(row.updated_at).map_err(storage)?,
    })
}

pub(crate) fn chain(row: spells::StoredTierChain) -> F<magic::TierChain> {
    Ok(magic::TierChain {
        scope: CommonsOrRoomKey::parse(row.scope).map_err(storage)?,
        tier: Slug::parse(row.tier).map_err(storage)?,
        chain: row.chain_json.0,
        strict_models: row.strict_models,
        updated_at: Rfc3339Timestamp::from_utc(row.updated_at).map_err(storage)?,
    })
}

pub(crate) fn cast(row: spells::StoredCast) -> F<magic::Cast> {
    let spells::CastReceipt {
        policy,
        evidence,
        decision,
    } = row.receipt.0;

    Ok(magic::Cast {
        cast_id: UuidLower::parse(&row.cast_id.to_string()).map_err(storage)?,
        room: RoomKey::parse(row.room).map_err(storage)?,
        spell_id: Slug::parse(row.spell_id).map_err(storage)?,
        honesty: atom(&row.honesty)?,
        phase: atom(&row.phase)?,
        bounces: row.bounces,
        target_digest: Sha256Hex::parse(row.target_digest).map_err(storage)?,
        policy: magic::CastPolicy {
            registry_scope: CommonsOrRoomKey::parse(policy.registry_scope).map_err(storage)?,
            spell_version: policy.spell_version,
            git_sha: policy.git_sha,
            max_bounces: policy.max_bounces,
            strict_models: policy.strict_models,
        },
        evidence: CastEvidence {
            manifest_targets: evidence.manifest_targets,
            covered: evidence.covered,
            not_covered: evidence.not_covered,
            findings: evidence.findings,
            bad_quotes: evidence.bad_quotes,
            verifier: evidence.verifier,
        },
        decision,
        created_at: Rfc3339Timestamp::from_utc(row.created_at).map_err(storage)?,
    })
}

pub(crate) fn eval(row: spells::StoredEval) -> F<magic::Eval> {
    let card = row.scorecard.0;

    Ok(magic::Eval {
        eval_id: UuidLower::parse(&row.eval_id.to_string()).map_err(storage)?,
        registry_scope: CommonsOrRoomKey::parse(row.registry_scope).map_err(storage)?,
        spell_id: Slug::parse(row.spell_id).map_err(storage)?,
        git_sha: row.git_sha,
        verdict: atom(&row.verdict)?,
        scorecard: magic::EvalScorecard {
            fidelity_ok: card.fidelity_ok,
            coverage_ok: card.coverage_ok,
            fallback_ok: card.fallback_ok,
            trials: card.trials,
            min_trials: card.min_trials,
            recall_bps: card.recall_bps,
            base_recall_bps: card.base_recall_bps,
            fp_bps: card.fp_bps,
            base_fp_bps: card.base_fp_bps,
            evidence: serde_json::to_string(&card.evidence).map_err(storage)?,
        },
        created_at: Rfc3339Timestamp::from_utc(row.created_at).map_err(storage)?,
    })
}

fn atom<A: StateAtom>(stored: &str) -> F<A> {
    A::parse(stored).ok_or_else(|| storage("unknown spell atom"))
}
