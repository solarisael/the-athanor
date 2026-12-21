//! Real PostgreSQL integration tests for `0053_spells.sql` and `akasha::spells`.
//!
//! Runs against `ATHANOR_SUBSTRATE_TEST_DATABASE_URL` inside isolated ephemeral
//! schemas using the canonical `run_migrations` runner (Lesson #406).

use std::ops::AsyncFnOnce;
use std::str::FromStr;

use akasha::migrations::run_migrations;
use akasha::spells::{
    latest_eval_run, list_effective_spells, list_recent_casts, record_cast, record_eval_run,
    resolve_tier_chains, upsert_spell, upsert_tier_chain,
};
use hearth::spells::{
    CastOutcome, EvalVerdict, HOUSE_SCOPE, ModelHonesty, ProofChecker, SpellCastInput, SpellClass,
    SpellDefinition, SpellEvalRunInput, TierChain,
};
use serde_json::json;
use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn isolated_database_url() -> TestResult<String> {
    let url = std::env::var("ATHANOR_SUBSTRATE_TEST_DATABASE_URL")?;
    let options = PgConnectOptions::from_str(&url)?;
    let database = options
        .get_database()
        .expect("explicit test database")
        .to_ascii_lowercase();
    assert!(
        database.contains("test") && !database.contains("solarisael"),
        "refusing a non-test or live database: {database}"
    );
    let lower = url.to_ascii_lowercase();
    assert!(
        !lower.contains("solarisael_memory") && !lower.contains("solarisael-house"),
        "refusing a live or production-looking database"
    );
    Ok(url)
}

/// Creates a dedicated ephemeral schema, runs production `run_migrations` twice
/// (plus re-applying `0053_spells.sql` directly to prove DDL idempotency and
/// column-contract verification), runs `observe`, then drops the schema.
async fn in_schema<T>(observe: impl AsyncFnOnce(&PgPool) -> TestResult<T>) -> TestResult<T> {
    let schema = format!("athanor_spells_{}", uuid::Uuid::new_v4().simple());
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(PgConnectOptions::from_str(&isolated_database_url()?)?)
        .await?;

    for statement in [
        format!("CREATE SCHEMA {schema}"),
        format!("SET search_path TO {schema}, public"),
    ] {
        sqlx::query(&statement).execute(&pool).await?;
    }

    let result = async {
        let first = run_migrations(&pool).await?;
        assert!(first.after.complete);
        assert_eq!(first.after.current_version, 53);

        // Second canonical run is a clean no-op.
        let second = run_migrations(&pool).await?;
        assert!(second.applied.is_empty());
        assert_eq!(second.after.current_version, 53);

        observe(&pool).await
    }
    .await;

    let _ = sqlx::query("ROLLBACK").execute(&pool).await;
    sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
        .execute(&pool)
        .await?;
    pool.close().await;

    result
}

fn spell_def(id: &str, version: &str, sha: Option<&str>) -> SpellDefinition {
    SpellDefinition {
        id: id.into(),
        version: version.into(),
        class: SpellClass::MapReduce,
        purpose: format!("Run {id} across target manifest with deterministic proof checks"),
        git_sha: sha.map(str::to_owned),
        inputs_schema: Some(json!({"type": "object", "required": ["targets"]})),
        eval_suite: Some(format!("evals/spells/{id}")),
        ..serde_json::from_str(include_str!("../../../spells/locust-swarm/spell.json")).unwrap()
    }
}

#[tokio::test]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL; creates and drops an isolated schema"]
async fn migration_0053_is_idempotent_and_detects_contract_drift() -> TestResult {
    in_schema(async |pool| {
        // Re-applying raw 0053_spells.sql must succeed cleanly against the matching contract.
        sqlx::raw_sql(include_str!("../../../substrate/migrations/0053_spells.sql"))
            .execute(pool)
            .await?;

        // Mutate a column contract and confirm 0053 refuses loudly.
        sqlx::query("ALTER TABLE spell_tier_chains ADD COLUMN rogue_col TEXT")
            .execute(pool)
            .await?;
        let drift = sqlx::raw_sql(include_str!("../../../substrate/migrations/0053_spells.sql"))
            .execute(pool)
            .await;
        let err = drift.expect_err(
            "0053_spells.sql must refuse a relation with a drifted column contract",
        );
        assert!(
            err.to_string().contains("different contract"),
            "unexpected drift error: {err}"
        );
        // The raw script opened BEGIN; before raising in DO $$; roll back the aborted tx.
        sqlx::query("ROLLBACK").execute(pool).await?;
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL; creates and drops an isolated schema"]
async fn spells_seed_and_room_override_house() -> TestResult {
    in_schema(async |pool| {
        let house_locust = spell_def("locust-swarm", "1.0.0", Some("293510a"));
        let house_gu_walk = SpellDefinition {
            class: SpellClass::StatefulWorkflow,
            proof_checkers: vec![ProofChecker::BrowserWalk, ProofChecker::CommandRepro],
            ..spell_def("gu-walk", "1.0.0", Some("293510a"))
        };

        let saved_house = upsert_spell(pool, HOUSE_SCOPE, true, &house_locust).await?;
        assert_eq!(saved_house.scope, HOUSE_SCOPE);
        assert!(saved_house.enabled);
        upsert_spell(pool, HOUSE_SCOPE, true, &house_gu_walk).await?;

        // Room "tuner" overrides locust-swarm (newer version, disabled) and adds room-only spell.
        let tuner_locust = spell_def("locust-swarm", "1.1.0", Some("abcdef1"));
        let tuner_custom = spell_def("gororoba", "1", None);
        upsert_spell(pool, "tuner", false, &tuner_locust).await?;
        upsert_spell(pool, "tuner", true, &tuner_custom).await?;

        // Another room's override must not leak into "tuner".
        upsert_spell(pool, "kodo", false, &spell_def("gu-walk", "2.0.0", None)).await?;

        let tuner_spells = list_effective_spells(pool, "tuner").await?;
        assert_eq!(tuner_spells.len(), 3);
        assert_eq!(tuner_spells[0].spell_id, "gororoba");
        assert_eq!(tuner_spells[0].scope, "tuner");
        assert_eq!(tuner_spells[1].spell_id, "gu-walk");
        assert_eq!(tuner_spells[1].scope, HOUSE_SCOPE);
        assert_eq!(tuner_spells[1].version, "1.0.0");
        assert_eq!(tuner_spells[2].spell_id, "locust-swarm");
        assert_eq!(tuner_spells[2].scope, "tuner");
        assert_eq!(tuner_spells[2].version, "1.1.0");
        assert!(!tuner_spells[2].enabled);

        // Room "kodo" sees its own gu-walk override + house locust-swarm, without tuner's gororoba.
        let kodo_spells = list_effective_spells(pool, "kodo").await?;
        assert_eq!(kodo_spells.len(), 2);
        assert_eq!(kodo_spells[0].spell_id, "gu-walk");
        assert_eq!(kodo_spells[0].scope, "kodo");
        assert_eq!(kodo_spells[1].spell_id, "locust-swarm");
        assert_eq!(kodo_spells[1].scope, HOUSE_SCOPE);
        assert!(kodo_spells[1].enabled);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL; creates and drops an isolated schema"]
async fn tier_chains_resolve_with_room_over_house_precedence() -> TestResult {
    in_schema(async |pool| {
        upsert_tier_chain(
            pool,
            &TierChain {
                tier: "swarm-cheap".into(),
                scope: HOUSE_SCOPE.into(),
                chain: vec![
                    "openai-codex/gpt-5.4-mini".into(),
                    "anthropic/claude-haiku-4-5".into(),
                ],
                strict_models: true,
            },
        )
        .await?;
        upsert_tier_chain(
            pool,
            &TierChain {
                tier: "verifier-sharp".into(),
                scope: HOUSE_SCOPE.into(),
                chain: vec!["anthropic/claude-opus-4-6".into()],
                strict_models: true,
            },
        )
        .await?;
        upsert_tier_chain(
            pool,
            &TierChain {
                tier: "swarm-cheap".into(),
                scope: "tuner".into(),
                chain: vec!["google/gemini-2.5-flash".into()],
                strict_models: false,
            },
        )
        .await?;

        let tuner = resolve_tier_chains(pool, "tuner").await?;
        assert_eq!(tuner.len(), 2);
        assert_eq!(tuner["swarm-cheap"].scope, "tuner");
        assert_eq!(tuner["swarm-cheap"].chain, vec!["google/gemini-2.5-flash"]);
        assert!(!tuner["swarm-cheap"].strict_models);
        assert_eq!(tuner["verifier-sharp"].scope, HOUSE_SCOPE);
        assert_eq!(
            tuner["verifier-sharp"].chain,
            vec!["anthropic/claude-opus-4-6"]
        );

        // Update room chain in place and verify upsert updates without duplicating.
        upsert_tier_chain(
            pool,
            &TierChain {
                tier: "swarm-cheap".into(),
                scope: "tuner".into(),
                chain: vec![
                    "google/gemini-2.5-flash".into(),
                    "openai-codex/gpt-5.4-mini".into(),
                ],
                strict_models: true,
            },
        )
        .await?;
        let updated = resolve_tier_chains(pool, "tuner").await?;
        assert_eq!(updated["swarm-cheap"].chain.len(), 2);
        assert!(updated["swarm-cheap"].strict_models);

        let kodo = resolve_tier_chains(pool, "kodo").await?;
        assert_eq!(kodo["swarm-cheap"].scope, HOUSE_SCOPE);
        assert_eq!(
            kodo["swarm-cheap"].chain,
            vec!["openai-codex/gpt-5.4-mini", "anthropic/claude-haiku-4-5"]
        );

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL; creates and drops an isolated schema"]
async fn cast_receipts_and_eval_scorecards_persist_by_git_sha() -> TestResult {
    in_schema(async |pool| {
        let delivered = record_cast(
            pool,
            &SpellCastInput {
                cast_id: "cast-001".into(),
                spell_id: "locust-swarm".into(),
                spell_version: "1.0.0".into(),
                git_sha: Some("293510a".into()),
                room: "tuner".into(),
                harness: "omp".into(),
                outcome: CastOutcome::Delivered,
                reason: None,
                model_honesty: ModelHonesty::Primary,
                manifest_count: 8,
                covered_count: 8,
                not_covered_count: 0,
                bounces: 0,
                receipt: json!({
                    "run": {"harness": "omp", "tier": "swarm-cheap"},
                    "verifier": {"sampledFindings": 2, "bounces": 0}
                }),
            },
        )
        .await?;
        assert_eq!(delivered.outcome, CastOutcome::Delivered);
        assert_eq!(delivered.model_honesty, ModelHonesty::Primary);

        let refused = record_cast(
            pool,
            &SpellCastInput {
                cast_id: "cast-002".into(),
                spell_id: "locust-swarm".into(),
                spell_version: "1.0.0".into(),
                git_sha: Some("293510a".into()),
                room: "kodo".into(),
                harness: "omp".into(),
                outcome: CastOutcome::Refused,
                reason: Some("RSilentFallback".into()),
                model_honesty: ModelHonesty::SilentFallback,
                manifest_count: 8,
                covered_count: 8,
                not_covered_count: 0,
                bounces: 1,
                receipt: json!({"run": {"resolvedModelIsFallback": true}}),
            },
        )
        .await?;
        assert_eq!(refused.outcome, CastOutcome::Refused);

        let all_locust = list_recent_casts(pool, Some("locust-swarm"), None, 10).await?;
        assert_eq!(all_locust.len(), 2);
        let tuner_only = list_recent_casts(pool, Some("locust-swarm"), Some("tuner"), 10).await?;
        assert_eq!(tuner_only.len(), 1);
        assert_eq!(tuner_only[0].cast_id, "cast-001");

        // Record eval scorecards across two commits and query by git_sha.
        record_eval_run(
            pool,
            &SpellEvalRunInput {
                eval_id: "eval-sha1-a".into(),
                spell_id: "locust-swarm".into(),
                spell_version: "1.0.0".into(),
                git_sha: "293510a".into(),
                verdict: EvalVerdict::RetryEval,
                trials: 2,
                recall_bp: 8800,
                false_findings: 0,
                fidelity_ok: true,
                coverage_ok: true,
                fallback_ok: true,
                scorecard: json!({"minTrials": 5, "cases": 10}),
            },
        )
        .await?;
        record_eval_run(
            pool,
            &SpellEvalRunInput {
                eval_id: "eval-sha1-b".into(),
                spell_id: "locust-swarm".into(),
                spell_version: "1.0.0".into(),
                git_sha: "293510a".into(),
                verdict: EvalVerdict::Allow,
                trials: 5,
                recall_bp: 9500,
                false_findings: 0,
                fidelity_ok: true,
                coverage_ok: true,
                fallback_ok: true,
                scorecard: json!({"minTrials": 5, "cases": 10}),
            },
        )
        .await?;
        record_eval_run(
            pool,
            &SpellEvalRunInput {
                eval_id: "eval-sha2-a".into(),
                spell_id: "locust-swarm".into(),
                spell_version: "1.1.0".into(),
                git_sha: "deadbeef".into(),
                verdict: EvalVerdict::Block,
                trials: 1,
                recall_bp: 5000,
                false_findings: 2,
                fidelity_ok: false,
                coverage_ok: true,
                fallback_ok: true,
                scorecard: json!({"failedCheck": "fidelity"}),
            },
        )
        .await?;

        let latest_sha1 = latest_eval_run(pool, "locust-swarm", Some("293510a"))
            .await?
            .expect("eval for 293510a");
        assert_eq!(latest_sha1.eval_id, "eval-sha1-b");
        assert_eq!(latest_sha1.verdict, EvalVerdict::Allow);
        assert_eq!(latest_sha1.recall_bp, 9500);

        let latest_any = latest_eval_run(pool, "locust-swarm", None)
            .await?
            .expect("latest eval");
        assert_eq!(latest_any.eval_id, "eval-sha2-a");
        assert_eq!(latest_any.git_sha, "deadbeef");
        assert_eq!(latest_any.verdict, EvalVerdict::Block);

        assert!(
            latest_eval_run(pool, "locust-swarm", Some("0000000"))
                .await?
                .is_none()
        );

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "requires ATHANOR_SUBSTRATE_TEST_DATABASE_URL; creates and drops an isolated schema"]
async fn postgres_constraints_refuse_invalid_rows_directly() -> TestResult {
    in_schema(async |pool| {
        // 1. Empty tier chain rejected by DB CHECK constraint.
        let empty_chain = sqlx::query(
            "INSERT INTO spell_tier_chains (tier, scope, chain, strict_models)
             VALUES ('swarm-cheap', 'house', '[]'::jsonb, true)",
        )
        .execute(pool)
        .await;
        assert!(empty_chain.is_err(), "empty chain must fail DB CHECK");

        // 2. Provider string leaked into tier slug rejected by DB CHECK constraint.
        let leaked_tier = sqlx::query(
            "INSERT INTO spell_tier_chains (tier, scope, chain, strict_models)
             VALUES ('anthropic/claude-haiku-4-5', 'house', '[\"anthropic/claude-haiku-4-5\"]'::jsonb, true)",
        )
        .execute(pool)
        .await;
        assert!(leaked_tier.is_err(), "provider/model tier must fail DB CHECK");

        // 3. Silent fallback claiming Delivered rejected by DB law CHECK constraint.
        let silent_delivered = sqlx::query(
            "INSERT INTO spell_casts (
                 cast_id, spell_id, spell_version, git_sha, room, harness,
                 outcome, model_honesty, manifest_count, covered_count,
                 not_covered_count, bounces, reason, receipt
             )
             VALUES (
                 'bad-cast-1', 'locust-swarm', '1.0.0', '293510a', 'tuner', 'omp',
                 'delivered', 'silent_fallback', 5, 5, 0, 0, 'RSilentFallback', '{}'::jsonb
             )",
        )
        .execute(pool)
        .await;
        assert!(
            silent_delivered.is_err(),
            "silent_fallback + delivered must fail DB CHECK"
        );

        // 4. Delivered with not_covered_count > 0 rejected by DB law CHECK constraint.
        let partial_delivered = sqlx::query(
            "INSERT INTO spell_casts (
                 cast_id, spell_id, spell_version, git_sha, room, harness,
                 outcome, model_honesty, manifest_count, covered_count,
                 not_covered_count, bounces, reason, receipt
             )
             VALUES (
                 'bad-cast-2', 'locust-swarm', '1.0.0', '293510a', 'tuner', 'omp',
                 'delivered', 'primary', 5, 4, 1, 0, NULL, '{}'::jsonb
             )",
        )
        .execute(pool)
        .await;
        assert!(
            partial_delivered.is_err(),
            "partial coverage + delivered must fail DB CHECK"
        );

        // 5. Eval run with failed hard invariant claiming Allow rejected by DB law CHECK constraint.
        let bad_verdict = sqlx::query(
            "INSERT INTO spell_eval_runs (
                 eval_id, spell_id, spell_version, git_sha, verdict, trials,
                 recall_bp, false_findings, fidelity_ok, coverage_ok,
                 fallback_ok, scorecard
             )
             VALUES (
                 'bad-eval-1', 'locust-swarm', '1.0.0', '293510a', 'allow', 5,
                 9500, 0, false, true, true, '{}'::jsonb
             )",
        )
        .execute(pool)
        .await;
        assert!(
            bad_verdict.is_err(),
            "failed hard check + allow must fail DB CHECK"
        );

        // 6. Eval recall_bp > 10000 rejected by DB CHECK constraint.
        let bad_recall = sqlx::query(
            "INSERT INTO spell_eval_runs (
                 eval_id, spell_id, spell_version, git_sha, verdict, trials,
                 recall_bp, false_findings, fidelity_ok, coverage_ok,
                 fallback_ok, scorecard
             )
             VALUES (
                 'bad-eval-2', 'locust-swarm', '1.0.0', '293510a', 'allow', 5,
                 10001, 0, true, true, true, '{}'::jsonb
             )",
        )
        .execute(pool)
        .await;
        assert!(bad_recall.is_err(), "recall_bp > 10000 must fail DB CHECK");

        // 7. Allow with zero trials rejected by DB CHECK constraint.
        let zero_trial_allow = sqlx::query(
            "INSERT INTO spell_eval_runs (
                 eval_id, spell_id, spell_version, git_sha, verdict, trials,
                 recall_bp, false_findings, fidelity_ok, coverage_ok,
                 fallback_ok, scorecard
             ) VALUES (
                 'bad-eval-zero', 'locust-swarm', '1.0.0', '293510a', 'allow', 0,
                 10000, 0, true, true, true, '{}'::jsonb
             )",
        )
        .execute(pool)
        .await;
        let err = zero_trial_allow.unwrap_err();
        assert_eq!(
            err.as_database_error().unwrap().constraint(),
            Some("spell_eval_runs_allow_trials_check")
        );

        let reason_law = Some("spell_casts_reason_law_check");
        let silent_law = Some("spell_casts_silent_fallback_law_check");
        let degraded_law = Some("spell_casts_degraded_law_check");

        for (index, (outcome, honesty, reason, covered, expected)) in [
            ("retry", "primary", None, 3, reason_law),
            ("refused", "primary", None, 3, reason_law),
            ("retry", "primary", Some("RBounceLimit"), 3, reason_law),
            ("refused", "primary", Some("RetryVerify"), 3, reason_law),
            ("delivered", "primary", Some("RBounceLimit"), 3, reason_law),
            ("degraded", "primary", None, 3, degraded_law),
            ("refused", "silent_fallback", Some("RUnverifiable"), 3, silent_law),
            ("retry", "silent_fallback", Some("RetryQuotes"), 3, silent_law),
            ("retry", "primary", Some("RetryCoverage"), 3, None),
            ("degraded", "primary", None, 0, None),
            ("degraded", "disclosed_fallback", None, 3, None),
        ].into_iter().enumerate() {
            let result = sqlx::query(
                "INSERT INTO spell_casts (
                     cast_id, spell_id, spell_version, git_sha, room, harness,
                     outcome, model_honesty, manifest_count, covered_count,
                     not_covered_count, bounces, reason, receipt
                 ) VALUES (
                     $1, 'locust-swarm', '1', '293510a', 'tuner', 'omp',
                     $2, $3, 3, $4, 3 - $4, 0, $5, '{}'::jsonb
                 )",
            )
            .bind(format!("cast-law-{index}"))
            .bind(outcome)
            .bind(honesty)
            .bind(covered)
            .bind(reason)
            .execute(pool)
            .await;

            if let Some(constraint) = expected {
                let error = result.unwrap_err();
                assert_eq!(
                    error.as_database_error().unwrap().constraint(),
                    Some(constraint),
                    "{outcome} {honesty} {reason:?}"
                );
            } else {
                result?;
            }
        }

        // Invalid git_sha rejected by DB CHECK constraint.
        let bad_sha = sqlx::query(
            "INSERT INTO spells (spell_id, scope, version, git_sha, enabled, definition)
             VALUES ('locust-swarm', 'house', '1.0.0', 'NOT_A_SHA', true, '{}'::jsonb)",
        )
        .execute(pool)
        .await;
        assert!(bad_sha.is_err(), "invalid git_sha must fail DB CHECK");

        Ok(())
    })
    .await
}
