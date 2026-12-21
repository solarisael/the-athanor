-- 0053: Spells — House registry, portable tier-to-model chains, cast receipts,
-- and longitudinal eval scorecards (GitHub issue #44, Layers 0 + 1).
--
-- Git owns built-in spell definitions, formal laws, and fixture packs.
-- PostgreSQL owns live installation state, room/house overrides, model-chain
-- bindings, cast receipts, and dated eval scorecards linked by `git_sha` and
-- `spell_version`.
--
-- Re-applicable against fresh state. A pre-existing relation must match the
-- column contract or this migration refuses loudly.

BEGIN;

DO $$
DECLARE
    relation_name    TEXT;
    qualified_name   TEXT;
    expected_columns TEXT[];
    actual_columns   TEXT[];
BEGIN
    FOREACH relation_name IN ARRAY ARRAY[
        'spells',
        'spell_tier_chains',
        'spell_casts',
        'spell_eval_runs'
    ] LOOP
        qualified_name := format('%I.%I', current_schema(), relation_name);
        CONTINUE WHEN to_regclass(qualified_name) IS NULL;

        CASE relation_name
            WHEN 'spells' THEN
                expected_columns := ARRAY[
                    'spell_id:text:required',
                    'scope:text:required',
                    'version:text:required',
                    'git_sha:text:nullable',
                    'enabled:boolean:required',
                    'definition:jsonb:required',
                    'created_at:timestamp with time zone:required',
                    'updated_at:timestamp with time zone:required'
                ];
            WHEN 'spell_tier_chains' THEN
                expected_columns := ARRAY[
                    'tier:text:required',
                    'scope:text:required',
                    'chain:jsonb:required',
                    'strict_models:boolean:required',
                    'updated_at:timestamp with time zone:required'
                ];
            WHEN 'spell_casts' THEN
                expected_columns := ARRAY[
                    'cast_id:text:required',
                    'spell_id:text:required',
                    'spell_version:text:required',
                    'git_sha:text:nullable',
                    'room:text:required',
                    'harness:text:required',
                    'outcome:text:required',
                    'reason:text:nullable',
                    'model_honesty:text:required',
                    'manifest_count:integer:required',
                    'covered_count:integer:required',
                    'not_covered_count:integer:required',
                    'bounces:integer:required',
                    'receipt:jsonb:required',
                    'created_at:timestamp with time zone:required'
                ];
            WHEN 'spell_eval_runs' THEN
                expected_columns := ARRAY[
                    'eval_id:text:required',
                    'spell_id:text:required',
                    'spell_version:text:required',
                    'git_sha:text:required',
                    'verdict:text:required',
                    'trials:integer:required',
                    'recall_bp:integer:required',
                    'false_findings:integer:required',
                    'fidelity_ok:boolean:required',
                    'coverage_ok:boolean:required',
                    'fallback_ok:boolean:required',
                    'scorecard:jsonb:required',
                    'created_at:timestamp with time zone:required'
                ];
        END CASE;

        SELECT array_agg(
                   format(
                       '%s:%s:%s',
                       a.attname,
                       format_type(a.atttypid, a.atttypmod),
                       CASE WHEN a.attnotnull THEN 'required' ELSE 'nullable' END
                   )
                   ORDER BY a.attnum
               )
          INTO actual_columns
          FROM pg_attribute a
         WHERE a.attrelid = qualified_name::regclass
           AND a.attnum > 0
           AND NOT a.attisdropped;

        IF actual_columns IS DISTINCT FROM expected_columns THEN
            RAISE EXCEPTION
                '% exists with a different contract; expected %, found %',
                relation_name, expected_columns, actual_columns;
        END IF;
    END LOOP;
END $$;

CREATE TABLE IF NOT EXISTS spells (
    spell_id   TEXT        NOT NULL,
    scope      TEXT        NOT NULL,
    version    TEXT        NOT NULL,
    git_sha    TEXT,
    enabled    BOOLEAN     NOT NULL DEFAULT TRUE,
    definition JSONB       NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),

    CONSTRAINT spells_pkey PRIMARY KEY (spell_id, scope),
    CONSTRAINT spells_spell_id_check
        CHECK (spell_id ~ '^[a-z0-9]+(-[a-z0-9]+)*$'),
    CONSTRAINT spells_scope_check
        CHECK (scope ~ '^[a-z0-9]+(-[a-z0-9]+)*$'),
    CONSTRAINT spells_version_check
        CHECK (version ~ '^([1-9][0-9]*|(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?)$'),
    CONSTRAINT spells_git_sha_check
        CHECK (git_sha IS NULL OR git_sha ~ '^[0-9a-f]{7,40}$'),
    CONSTRAINT spells_definition_object_check
        CHECK (jsonb_typeof(definition) = 'object')
);

CREATE INDEX IF NOT EXISTS spells_scope_idx
    ON spells (scope, spell_id);

DROP TRIGGER IF EXISTS spells_updated_at ON spells;
CREATE TRIGGER spells_updated_at BEFORE UPDATE ON spells
    FOR EACH ROW EXECUTE FUNCTION substrate_set_updated_at();

CREATE TABLE IF NOT EXISTS spell_tier_chains (
    tier          TEXT        NOT NULL,
    scope         TEXT        NOT NULL,
    chain         JSONB       NOT NULL,
    strict_models BOOLEAN     NOT NULL DEFAULT TRUE,
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),

    CONSTRAINT spell_tier_chains_pkey PRIMARY KEY (tier, scope),
    CONSTRAINT spell_tier_chains_tier_check
        CHECK (tier ~ '^[a-z0-9]+(-[a-z0-9]+)*$'),
    CONSTRAINT spell_tier_chains_scope_check
        CHECK (scope ~ '^[a-z0-9]+(-[a-z0-9]+)*$'),
    CONSTRAINT spell_tier_chains_chain_check
        CHECK (jsonb_typeof(chain) = 'array' AND jsonb_array_length(chain) > 0)
);

CREATE INDEX IF NOT EXISTS spell_tier_chains_scope_idx
    ON spell_tier_chains (scope, tier);

DROP TRIGGER IF EXISTS spell_tier_chains_updated_at ON spell_tier_chains;
CREATE TRIGGER spell_tier_chains_updated_at BEFORE UPDATE ON spell_tier_chains
    FOR EACH ROW EXECUTE FUNCTION substrate_set_updated_at();

CREATE TABLE IF NOT EXISTS spell_casts (
    cast_id           TEXT        NOT NULL,
    spell_id          TEXT        NOT NULL,
    spell_version     TEXT        NOT NULL,
    git_sha           TEXT,
    room              TEXT        NOT NULL,
    harness           TEXT        NOT NULL,
    outcome           TEXT        NOT NULL,
    reason            TEXT,
    model_honesty     TEXT        NOT NULL,
    manifest_count    INTEGER     NOT NULL,
    covered_count     INTEGER     NOT NULL,
    not_covered_count INTEGER     NOT NULL,
    bounces           INTEGER     NOT NULL DEFAULT 0,
    receipt           JSONB       NOT NULL,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),

    CONSTRAINT spell_casts_pkey PRIMARY KEY (cast_id),
    CONSTRAINT spell_casts_cast_id_check
        CHECK (btrim(cast_id) <> ''),
    CONSTRAINT spell_casts_spell_id_check
        CHECK (spell_id ~ '^[a-z0-9]+(-[a-z0-9]+)*$'),
    CONSTRAINT spell_casts_version_check
        CHECK (spell_version ~ '^([1-9][0-9]*|(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?)$'),
    CONSTRAINT spell_casts_git_sha_check
        CHECK (git_sha IS NULL OR git_sha ~ '^[0-9a-f]{7,40}$'),
    CONSTRAINT spell_casts_room_check
        CHECK (room ~ '^[a-z0-9]+(-[a-z0-9]+)*$'),
    CONSTRAINT spell_casts_harness_check
        CHECK (btrim(harness) <> ''),
    CONSTRAINT spell_casts_outcome_check
        CHECK (outcome IN ('delivered', 'degraded', 'retry', 'refused')),
    CONSTRAINT spell_casts_model_honesty_check
        CHECK (model_honesty IN ('primary', 'disclosed_fallback', 'unverifiable', 'silent_fallback')),
    CONSTRAINT spell_casts_counts_check
        CHECK (
            manifest_count >= 0
            AND covered_count >= 0
            AND not_covered_count >= 0
            AND covered_count + not_covered_count <= manifest_count
            AND bounces >= 0
        ),
    CONSTRAINT spell_casts_silent_fallback_law_check
        CHECK (
            model_honesty <> 'silent_fallback'
            OR (outcome = 'refused' AND reason = 'RSilentFallback')
        ),
    CONSTRAINT spell_casts_reason_law_check
        CHECK (
            (outcome = 'delivered' AND reason IS NULL)
            OR (outcome = 'degraded')
            OR (outcome = 'retry' AND reason IS NOT NULL
                AND reason IN ('RetryCoverage', 'RetryQuotes', 'RetryVerify'))
            OR (outcome = 'refused' AND reason IS NOT NULL
                AND reason IN ('RSilentFallback', 'RUnverifiable', 'REmptyManifest', 'RBounceLimit'))
        ),
    CONSTRAINT spell_casts_delivered_law_check
        CHECK (
            outcome <> 'delivered'
            OR (
                manifest_count > 0
                AND covered_count = manifest_count
                AND not_covered_count = 0
                AND model_honesty = 'primary'
            )
        ),
    CONSTRAINT spell_casts_degraded_law_check
        CHECK (
            outcome <> 'degraded'
            OR (
                manifest_count > 0
                AND covered_count + not_covered_count = manifest_count
                AND model_honesty <> 'silent_fallback'
                AND (not_covered_count > 0 OR model_honesty <> 'primary')
            )
        ),
    CONSTRAINT spell_casts_receipt_object_check
        CHECK (jsonb_typeof(receipt) = 'object')
);

CREATE INDEX IF NOT EXISTS spell_casts_spell_created_idx
    ON spell_casts (spell_id, created_at DESC, cast_id DESC);

CREATE INDEX IF NOT EXISTS spell_casts_room_created_idx
    ON spell_casts (room, created_at DESC, cast_id DESC);

CREATE TABLE IF NOT EXISTS spell_eval_runs (
    eval_id        TEXT        NOT NULL,
    spell_id       TEXT        NOT NULL,
    spell_version  TEXT        NOT NULL,
    git_sha        TEXT        NOT NULL,
    verdict        TEXT        NOT NULL,
    trials         INTEGER     NOT NULL,
    recall_bp      INTEGER     NOT NULL,
    false_findings INTEGER     NOT NULL,
    fidelity_ok    BOOLEAN     NOT NULL,
    coverage_ok    BOOLEAN     NOT NULL,
    fallback_ok    BOOLEAN     NOT NULL,
    scorecard      JSONB       NOT NULL,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),

    CONSTRAINT spell_eval_runs_pkey PRIMARY KEY (eval_id),
    CONSTRAINT spell_eval_runs_eval_id_check
        CHECK (btrim(eval_id) <> ''),
    CONSTRAINT spell_eval_runs_spell_id_check
        CHECK (spell_id ~ '^[a-z0-9]+(-[a-z0-9]+)*$'),
    CONSTRAINT spell_eval_runs_version_check
        CHECK (spell_version ~ '^([1-9][0-9]*|(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?)$'),
    CONSTRAINT spell_eval_runs_git_sha_check
        CHECK (git_sha ~ '^[0-9a-f]{7,40}$'),
    CONSTRAINT spell_eval_runs_verdict_check
        CHECK (verdict IN ('allow', 'retry_eval', 'escalate', 'block')),
    CONSTRAINT spell_eval_runs_trials_check
        CHECK (trials >= 0),
    CONSTRAINT spell_eval_runs_allow_trials_check
        CHECK (verdict <> 'allow' OR trials > 0),
    CONSTRAINT spell_eval_runs_recall_bp_check
        CHECK (recall_bp >= 0 AND recall_bp <= 10000),
    CONSTRAINT spell_eval_runs_false_findings_check
        CHECK (false_findings >= 0),
    CONSTRAINT spell_eval_runs_hard_checks_law_check
        CHECK ((fidelity_ok AND coverage_ok AND fallback_ok) OR verdict = 'block'),
    CONSTRAINT spell_eval_runs_scorecard_object_check
        CHECK (jsonb_typeof(scorecard) = 'object')
);

CREATE INDEX IF NOT EXISTS spell_eval_runs_spell_created_idx
    ON spell_eval_runs (spell_id, created_at DESC, eval_id DESC);

CREATE INDEX IF NOT EXISTS spell_eval_runs_spell_sha_idx
    ON spell_eval_runs (spell_id, git_sha, created_at DESC, eval_id DESC);

COMMIT;
