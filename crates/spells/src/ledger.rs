use crate::{
    CastEvidence, CastPolicy, CastReceipt, Error, EvalRun, EvalScorecard, StoredCast, StoredEval,
    validate_git_sha,
};
use hearth::machines::{
    StateAtom,
    spells::{
        CastDecision, CastDecisionInput, CastPhase, decision_to_event, evaluate_cast,
        evaluate_ratchet, step_cast,
    },
    spirits::SpiritLifecycle,
};
use hearth_ids::{CommonsOrRoomKey, OperatorKey, RoomKey, Slug};
use protocol::commands::runtime::SpellCastRecord;
use sqlx::{PgPool, types::Json};
/// Verify a terminal protocol claim against Hearth before appending it.
/// The insert guard rejects policy changes between resolution and persistence.
pub async fn record_cast(
    pool: &PgPool,
    room: &RoomKey,
    cast: &SpellCastRecord,
    evidence: CastEvidence,
) -> Result<StoredCast, Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT 1 FROM spirits WHERE room=$1 AND status=$2 FOR SHARE")
        .bind(room.as_str())
        .bind(SpiritLifecycle::Active.as_str())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::InactiveSpirit)?;

    let policy: CastPolicy = sqlx::query_as("SELECT * FROM spell_cast_policy($1, $2)")
        .bind(room.as_str())
        .bind(cast.spell_id().as_str())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::Invalid("spell not registered in this room"))?;

    let decision = check_cast(cast, &policy, evidence)?;
    let receipt = CastReceipt {
        policy,
        evidence,
        decision,
    };

    let stored = sqlx::query_as(
        "INSERT INTO spell_casts
            (cast_id, room, spell_id, honesty, phase, bounces, target_digest, registry_scope, receipt)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)
         RETURNING *",
    )
    .bind(cast.cast_id().into_inner())
    .bind(room.as_str())
    .bind(cast.spell_id().as_str())
    .bind(cast.honesty().as_str())
    .bind(cast.phase().as_str())
    .bind(cast.bounces())
    .bind(cast.target_digest().as_str())
    .bind(&receipt.policy.registry_scope)
    .bind(Json(&receipt))
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(stored)
}

fn check_cast(
    cast: &SpellCastRecord,
    policy: &CastPolicy,
    evidence: CastEvidence,
) -> Result<CastDecision, Error> {
    if !policy.enabled {
        return Err(Error::SpellDisabled);
    }
    if u64::from(evidence.covered) + u64::from(evidence.not_covered)
        > u64::from(evidence.manifest_targets)
    {
        return Err(Error::Invalid("cast coverage exceeds the manifest"));
    }

    let decision = evaluate_cast(&CastDecisionInput {
        strict_models: policy.strict_models,
        honesty: cast.honesty(),
        manifest_targets: evidence.manifest_targets,
        covered: evidence.covered,
        not_covered: evidence.not_covered,
        findings: evidence.findings,
        bad_quotes: evidence.bad_quotes,
        clean_sample_required: true,
        verifier: evidence.verifier,
        bounces: cast.bounces() as u32,
        max_bounces: u32::try_from(policy.max_bounces)
            .map_err(|_| Error::Invalid("invalid registry bounce cap"))?,
    });
    let (phase, _) = step_cast(
        cast.cast_id().into_inner().to_string(),
        CastPhase::Running,
        decision_to_event(decision),
    )
    .map_err(|_| Error::Invalid("illegal cast transition"))?;

    if phase != cast.phase() {
        return Err(Error::Invalid(
            "cast phase disagrees with evidence or effective policy",
        ));
    }

    Ok(decision)
}

/// `None` reads every room bound to this operator, never another operator's receipts.
pub async fn list_recent_casts(
    pool: &PgPool,
    operator: &OperatorKey,
    room: Option<&RoomKey>,
    spell: Option<&Slug>,
    limit: i64,
) -> Result<Vec<StoredCast>, Error> {
    if !(1..=i64::from(u16::MAX)).contains(&limit) {
        return Err(Error::Invalid("cast limit must be a positive u16"));
    }

    Ok(sqlx::query_as(
        "SELECT * FROM spell_casts
        WHERE registry_scope IS NOT NULL
          AND room IN (SELECT room FROM spirits WHERE operator_key=$1)
          AND ($2::text IS NULL OR room=$2) AND ($3::text IS NULL OR spell_id=$3)
        ORDER BY created_at DESC, cast_id DESC LIMIT $4",
    )
    .bind(operator.as_str())
    .bind(room.map(RoomKey::as_str))
    .bind(spell.map(Slug::as_str))
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

/// Store the decision derived by Hearth, never a caller-asserted verdict.
pub async fn record_eval_run(
    pool: &PgPool,
    scope: &CommonsOrRoomKey,
    run: &EvalRun<'_>,
) -> Result<StoredEval, Error> {
    validate_git_sha(run.git_sha)?;
    let input = &run.decision;

    if input.recall_bps > 10_000
        || input.base_recall_bps > 10_000
        || input.fp_bps > 10_000
        || input.base_fp_bps > 10_000
    {
        return Err(Error::Invalid("evaluation basis points exceed 10000"));
    }

    let verdict = evaluate_ratchet(input);
    let scorecard = EvalScorecard {
        fidelity_ok: input.fidelity_ok,
        coverage_ok: input.coverage_ok,
        fallback_ok: input.fallback_ok,
        trials: input.trials,
        min_trials: input.min_trials,
        recall_bps: input.recall_bps,
        base_recall_bps: input.base_recall_bps,
        fp_bps: input.fp_bps,
        base_fp_bps: input.base_fp_bps,
        evidence: run.evidence,
    };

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
