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
