-- The registry stored identity and revision twice. Keep the indexed values in
-- the definition, where the installed policy resolver now reads them.
INSERT INTO spells (spell_id, scope, definition, enabled, updated_at)
SELECT doc->>'spell_id', pg_temp.import_scope(doc->>'scope'),
       ((doc->'definition') - 'gitSha'::text) || jsonb_build_object('id', doc->'spell_id', 'version', doc->'version')
           || CASE WHEN doc->>'git_sha' IS NULL THEN '{}'::jsonb
                   ELSE jsonb_build_object('gitSha', doc->'git_sha') END,
       (doc->>'enabled')::boolean, (doc->>'updated_at')::timestamptz
FROM legacy WHERE rel = 'spells';

INSERT INTO spell_tier_chains (scope, tier, chain_json, strict_models, updated_at)
SELECT pg_temp.import_scope(doc->>'scope'), doc->>'tier', doc->'chain', (doc->>'strict_models')::boolean,
       (doc->>'updated_at')::timestamptz
FROM legacy WHERE rel = 'spell_tier_chains';

-- Legacy IDs are case-sensitive text, including harness-generated run names.
-- Keep the exact key in the evidence even when the ledger needs a new UUID.
CREATE FUNCTION pg_temp.spell_uuid(kind text, id text) RETURNS uuid
LANGUAGE sql IMMUTABLE STRICT AS $$
    SELECT CASE WHEN id ~ '^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$' THEN id::uuid
                ELSE md5(kind || ':' || id)::uuid END
$$;

-- Receipt and scorecard payloads were free-form JSON, unlike the counters in
-- the ledger. A missing or malformed observation must not become zero.
CREATE FUNCTION pg_temp.spell_uint(value jsonb) RETURNS bigint
LANGUAGE sql IMMUTABLE STRICT AS $$
    SELECT CASE WHEN value::text ~ '^[0-9]{1,10}$' THEN
        CASE WHEN value::bigint <= 4294967295 THEN value::bigint END
    END
$$;

WITH casts AS (
    SELECT doc, pg_temp.import_room(doc->>'room') AS room, doc->>'spell_id' AS spell_id,
           doc->>'outcome' AS phase, doc->>'model_honesty' AS honesty,
           doc->'receipt' AS receipt, (doc->>'bounces')::integer AS bounces
    FROM legacy WHERE rel = 'spell_casts'
), observations AS (
    SELECT c.*, p.registry_scope, to_jsonb(p) AS policy,
           lower(receipt->>'targetDigest') AS digest,
           pg_temp.spell_uint(receipt->'findings') AS findings,
           pg_temp.spell_uint(receipt->'badQuotes') AS bad_quotes,
           pg_temp.spell_uint(receipt #> '{verifier,sampled}') AS sampled,
           pg_temp.spell_uint(receipt #> '{verifier,cleanSampled}') AS clean_sampled,
           receipt #>> '{verifier,kind}' AS verifier_kind,
           CASE WHEN honesty = 'silent_fallback' THEN 'RSilentFallback'
                WHEN honesty = 'unverifiable' AND p.strict_models THEN 'RUnverifiable'
                WHEN doc->>'manifest_count' = '0' THEN 'REmptyManifest'
                WHEN bounces > p.max_bounces THEN 'RBounceLimit' END AS refusal
    FROM casts c LEFT JOIN LATERAL spell_cast_policy(c.room, c.spell_id) p ON true
), classified AS (
    SELECT *, CASE
        WHEN phase = 'retry' THEN 'retry is not a terminal cast'
        WHEN (policy->>'enabled')::boolean IS NOT TRUE
          OR policy->>'spell_version' IS DISTINCT FROM doc->>'spell_version'
          OR policy->>'git_sha' IS DISTINCT FROM doc->>'git_sha'
          OR policy->>'strict_models' IS NULL OR policy->>'max_bounces' IS NULL
          OR (receipt ? 'strictModels' AND receipt->'strictModels' IS DISTINCT FROM policy->'strict_models')
          OR (receipt ? 'maxBounces' AND receipt->'maxBounces' IS DISTINCT FROM policy->'max_bounces')
          THEN 'effective cast policy unavailable or changed'
        WHEN (digest ~ '^[0-9a-f]{64}$') IS NOT TRUE THEN 'no complete target digest'
        WHEN findings IS NULL OR bad_quotes IS NULL
          OR (verifier_kind IN ('VNotRun', 'VFailed') OR
              (verifier_kind = 'VPassed' AND sampled IS NOT NULL AND clean_sampled IS NOT NULL)) IS NOT TRUE
          THEN 'incomplete cast observations'
        WHEN (phase = 'refused') <> (refusal IS NOT NULL)
          OR (phase = 'refused' AND refusal IS DISTINCT FROM doc->>'reason')
          OR (phase <> 'refused' AND (bad_quotes > 0 OR verifier_kind <> 'VPassed'
              OR CASE WHEN findings = 0 THEN clean_sampled ELSE sampled END = 0))
          THEN 'terminal decision conflicts with cast evidence'
    END AS reason
    FROM observations
), archived AS (
    INSERT INTO import_archive (rel, doc, reason)
    SELECT 'spell_casts', doc, reason FROM classified WHERE reason IS NOT NULL
)
INSERT INTO spell_casts (cast_id, room, spell_id, honesty, phase, bounces, target_digest,
                         registry_scope, receipt, created_at)
SELECT pg_temp.spell_uuid('cast', doc->>'cast_id'), room, spell_id, honesty, phase, bounces,
       digest, registry_scope, jsonb_build_object(
           'legacy', doc, 'policy', policy,
           'evidence', jsonb_build_object(
               'manifest_targets', doc->'manifest_count', 'covered', doc->'covered_count',
               'not_covered', doc->'not_covered_count', 'findings', findings, 'bad_quotes', bad_quotes,
               'verifier', CASE verifier_kind
                   WHEN 'VNotRun' THEN '{"status":"not_run"}'::jsonb
                   WHEN 'VFailed' THEN '{"status":"failed"}'::jsonb
                   WHEN 'VPassed' THEN jsonb_build_object('status', 'passed',
                       'findings_sampled', sampled, 'clean_sampled', clean_sampled) END),
           'decision', jsonb_build_object('outcome', phase) || CASE WHEN phase = 'refused' THEN
               jsonb_build_object('reason', CASE refusal
                   WHEN 'RSilentFallback' THEN 'silent_fallback' WHEN 'RUnverifiable' THEN 'unverifiable'
                   WHEN 'REmptyManifest' THEN 'empty_manifest' WHEN 'RBounceLimit' THEN 'bounce_limit' END)
               ELSE '{}'::jsonb END),
       (doc->>'created_at')::timestamptz
FROM classified WHERE reason IS NULL;

-- Evaluations had no scope column. Never break an ambiguous registry tie by
-- picking house. False findings were counts, not basis points: only a zero
-- count on completed trials has a known rate without a denominator.
WITH runs AS (
    SELECT doc, doc->'scorecard' AS card, doc->>'spell_id' AS spell_id
    FROM legacy WHERE rel = 'spell_eval_runs'
), observations AS (
    SELECT r.*, binding.scope,
           pg_temp.spell_uint(coalesce(card->'minTrials', card #> '{baseline,minTrials}')) AS min_trials,
           pg_temp.spell_uint(coalesce(card->'baseRecallBps', card #> '{baseline,minRecallBp}')) AS base_recall,
           CASE WHEN card ? 'fpBps' THEN pg_temp.spell_uint(card->'fpBps')
                WHEN doc->>'false_findings' = '0' AND doc->>'trials' <> '0' THEN 0 END AS fp,
           CASE WHEN card ? 'baseFpBps' THEN pg_temp.spell_uint(card->'baseFpBps')
                WHEN card #> '{baseline,maxFalseFindings}' = '0'::jsonb THEN 0 END AS base_fp
    FROM runs r LEFT JOIN LATERAL (
        SELECT min(scope) AS scope FROM spells s
        WHERE s.spell_id = r.spell_id AND (CASE WHEN card ? 'registryScope'
            THEN scope = pg_temp.import_scope(card->>'registryScope')
            ELSE s.definition->>'version' = doc->>'spell_version'
                 AND (s.definition->>'gitSha' IS NULL OR s.definition->>'gitSha' = doc->>'git_sha') END)
        HAVING count(*) = 1
    ) binding ON true
), classified AS (
    SELECT *, CASE
        WHEN scope IS NULL THEN 'missing or ambiguous evaluation registry binding'
        WHEN min_trials IS NULL OR (base_recall <= 10000 AND fp <= 10000 AND base_fp <= 10000) IS NOT TRUE
            THEN 'missing or invalid evaluation baseline or false-positive rates'
    END AS reason
    FROM observations
), archived AS (
    INSERT INTO import_archive (rel, doc, reason)
    SELECT 'spell_eval_runs', doc, reason FROM classified WHERE reason IS NOT NULL
)
INSERT INTO spell_eval_runs (eval_id, spell_id, registry_scope, git_sha, verdict, scorecard, created_at)
SELECT pg_temp.spell_uuid('eval', doc->>'eval_id'), spell_id, scope, doc->>'git_sha', doc->>'verdict',
       jsonb_build_object('fidelityOk', doc->'fidelity_ok', 'coverageOk', doc->'coverage_ok',
           'fallbackOk', doc->'fallback_ok', 'trials', doc->'trials', 'minTrials', min_trials,
           'recallBps', doc->'recall_bp', 'baseRecallBps', base_recall, 'fpBps', fp,
           'baseFpBps', base_fp, 'evidence', doc),
       (doc->>'created_at')::timestamptz
FROM classified WHERE reason IS NULL;
