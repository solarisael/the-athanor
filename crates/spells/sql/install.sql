ALTER TABLE spells ADD COLUMN IF NOT EXISTS enabled boolean NOT NULL DEFAULT true;
ALTER TABLE spell_tier_chains ADD COLUMN IF NOT EXISTS strict_models boolean NOT NULL DEFAULT true;
ALTER TABLE spell_casts ADD COLUMN IF NOT EXISTS registry_scope text NOT NULL
    CHECK (registry_scope IN (room, 'house'));
ALTER TABLE spell_eval_runs ADD COLUMN IF NOT EXISTS registry_scope text NOT NULL;
ALTER TABLE spell_eval_runs ADD COLUMN IF NOT EXISTS git_sha text NOT NULL
    CHECK (git_sha ~ '^[0-9a-f]{7,40}$');

DO $$ BEGIN
    IF NOT EXISTS (SELECT FROM pg_constraint WHERE conrelid = 'spell_casts'::regclass AND conname = 'spell_casts_registry_fk') THEN
        ALTER TABLE spell_casts ADD CONSTRAINT spell_casts_registry_fk
            FOREIGN KEY (spell_id, registry_scope) REFERENCES spells (spell_id, scope);
    END IF;
    IF NOT EXISTS (SELECT FROM pg_constraint WHERE conrelid = 'spell_eval_runs'::regclass AND conname = 'spell_eval_runs_registry_fk') THEN
        ALTER TABLE spell_eval_runs ADD CONSTRAINT spell_eval_runs_registry_fk
            FOREIGN KEY (spell_id, registry_scope) REFERENCES spells (spell_id, scope);
    END IF;
END $$;

CREATE OR REPLACE FUNCTION effective_spells(request_scope text)
RETURNS SETOF spells LANGUAGE sql STABLE AS $$
    SELECT DISTINCT ON (spell_id) *
    FROM spells WHERE scope IN (request_scope, 'house')
    ORDER BY spell_id, (scope = request_scope) DESC
$$;

CREATE OR REPLACE FUNCTION effective_spell_tiers(request_scope text)
RETURNS SETOF spell_tier_chains LANGUAGE sql STABLE AS $$
    SELECT DISTINCT ON (tier) *
    FROM spell_tier_chains WHERE scope IN (request_scope, 'house')
    ORDER BY tier, (scope = request_scope) DESC
$$;

-- A receipt describes the registry at decision time, not the next upsert.
CREATE OR REPLACE FUNCTION spell_cast_policy(request_scope text, requested_spell text)
RETURNS TABLE (registry_scope text, spell_version text, git_sha text,
               enabled boolean, max_bounces bigint, strict_models boolean)
LANGUAGE sql STABLE AS $$
    SELECT s.scope, s.definition->>'version', s.definition->>'gitSha',
           s.enabled, (s.definition->>'bounceCap')::bigint,
           -- Aggregate honesty cannot identify which role fell back.
           -- Only explicit non-strict bindings for every role relax the gate.
           (SELECT bool_or(coalesce(t.strict_models, true))
            FROM jsonb_each(s.definition->'roles') AS role
            LEFT JOIN effective_spell_tiers(request_scope) t ON t.tier = role.value->>'tier')
    FROM effective_spells(request_scope) s WHERE s.spell_id = requested_spell
$$;

ALTER TABLE spell_casts ADD COLUMN IF NOT EXISTS receipt jsonb NOT NULL;


CREATE OR REPLACE FUNCTION guard_spell_cast() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    policy record;
    evidence jsonb := NEW.receipt->'evidence';
    manifest bigint := (evidence->>'manifest_targets')::bigint;
    covered bigint := (evidence->>'covered')::bigint;
    uncovered bigint := (evidence->>'not_covered')::bigint;
BEGIN
    SELECT * INTO policy FROM spell_cast_policy(NEW.room, NEW.spell_id);
    IF NOT FOUND OR NEW.registry_scope IS DISTINCT FROM policy.registry_scope
       OR NEW.receipt->'policy' IS DISTINCT FROM to_jsonb(policy) THEN
        RAISE EXCEPTION 'cast policy changed or is not effective' USING ERRCODE = '23514';
    END IF;

    IF NEW.receipt #>> '{decision,outcome}' IS DISTINCT FROM NEW.phase
       OR (manifest >= 0 AND covered >= 0 AND uncovered >= 0 AND covered + uncovered <= manifest) IS NOT TRUE THEN
        RAISE EXCEPTION 'invalid cast accounting' USING ERRCODE = '23514';
    END IF;

    IF NEW.phase = 'refused' THEN
        IF NEW.receipt #>> '{decision,reason}' IS DISTINCT FROM (CASE
            WHEN NEW.honesty = 'silent_fallback' THEN 'silent_fallback'
            WHEN NEW.honesty = 'unverifiable' AND policy.strict_models THEN 'unverifiable'
            WHEN manifest = 0 THEN 'empty_manifest'
            WHEN NEW.bounces > policy.max_bounces THEN 'bounce_limit'
            ELSE NULL
        END) OR NEW.receipt #>> '{decision,reason}' IS NULL THEN
            RAISE EXCEPTION 'cast refusal reason mismatch' USING ERRCODE = '23514';
        END IF;
    ELSIF (policy.enabled AND NEW.bounces <= policy.max_bounces
        AND NOT (policy.strict_models AND NEW.honesty = 'unverifiable')
        AND manifest > 0 AND covered + uncovered = manifest
        AND (NEW.phase = 'delivered') = (NEW.honesty = 'primary' AND uncovered = 0)
        AND evidence->>'bad_quotes' = '0'
        AND evidence #>> '{verifier,status}' = 'passed'
        AND CASE WHEN (evidence->>'findings')::bigint = 0
                 THEN (evidence #>> '{verifier,clean_sampled}')::bigint > 0
                 ELSE (evidence #>> '{verifier,findings_sampled}')::bigint > 0 END
    ) IS NOT TRUE THEN
        RAISE EXCEPTION 'cast evidence does not allow delivery' USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END $$;

CREATE OR REPLACE TRIGGER spell_cast_evidence
    BEFORE INSERT ON spell_casts FOR EACH ROW EXECUTE FUNCTION guard_spell_cast();
DO $$ BEGIN
    IF NOT EXISTS (SELECT FROM pg_constraint WHERE conrelid = 'spells'::regclass
                   AND conname = 'spells_definition_identity') THEN
        ALTER TABLE spells ADD CONSTRAINT spells_definition_identity CHECK (
            definition->>'id' IS NOT DISTINCT FROM spell_id
        );
    END IF;
    IF NOT EXISTS (SELECT FROM pg_constraint WHERE conrelid = 'spell_eval_runs'::regclass
                   AND conname = 'spell_eval_hard_checks') THEN
        ALTER TABLE spell_eval_runs ADD CONSTRAINT spell_eval_hard_checks CHECK (
            (verdict = 'block' OR scorecard @> '{"fidelityOk":true,"coverageOk":true,"fallbackOk":true}')
            AND (verdict <> 'allow' OR coalesce((scorecard->>'trials')::bigint,0) > 0)
        );
    END IF;
END $$;
