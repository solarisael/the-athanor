ALTER TABLE lessons ADD COLUMN IF NOT EXISTS revision bigint NOT NULL DEFAULT 1;

-- Add the authority columns and their checks together on pre-authority Houses.
ALTER TABLE lessons
    ADD COLUMN IF NOT EXISTS rule text
        CHECK (char_length(rule) <= 240 AND rule ~ '[^[:space:]]' AND rule !~ E'[\r\n\u2028\u2029]'),
    ADD COLUMN IF NOT EXISTS authority_state text NOT NULL DEFAULT 'active'
        CHECK (authority_state IN ('active', 'superseded', 'archived')),
    ADD COLUMN IF NOT EXISTS superseded_by bigint REFERENCES lessons(id)
        CHECK ((authority_state = 'superseded') = (superseded_by IS NOT NULL))
        CHECK (superseded_by IS NULL OR (superseded_by > 0 AND superseded_by <> id)),
    ADD COLUMN IF NOT EXISTS archived_at timestamptz
        CHECK ((authority_state = 'archived') = (archived_at IS NOT NULL));

CREATE UNIQUE INDEX IF NOT EXISTS lessons_active_slug_uidx
    ON lessons (family, scope, slug)
    WHERE authority_state = 'active';
ALTER TABLE lessons DROP CONSTRAINT IF EXISTS lessons_family_scope_slug_key;

CREATE OR REPLACE TRIGGER lessons_authority_guard
    BEFORE INSERT OR UPDATE ON lessons
    FOR EACH ROW EXECUTE FUNCTION athanor_guard_record_authority();

CREATE TABLE IF NOT EXISTS lesson_embeddings (
    lesson_id bigint PRIMARY KEY REFERENCES lessons(id) ON DELETE CASCADE,
    model text NOT NULL CHECK (model <> ''),
    embedding real[] NOT NULL CHECK (cardinality(embedding) > 0),
    dimensions integer GENERATED ALWAYS AS (cardinality(embedding)) STORED,
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE OR REPLACE FUNCTION invalidate_lesson_embedding() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM lesson_embeddings WHERE lesson_id = OLD.id;
    RETURN NULL;
END;
$$;

CREATE OR REPLACE TRIGGER lessons_invalidate_embedding
    AFTER UPDATE ON lessons
    FOR EACH ROW WHEN (OLD.title IS DISTINCT FROM NEW.title
                    OR OLD.rule IS DISTINCT FROM NEW.rule
                    OR OLD.body IS DISTINCT FROM NEW.body)
    EXECUTE FUNCTION invalidate_lesson_embedding();

CREATE OR REPLACE FUNCTION advance_lesson_revision() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    NEW.revision := OLD.revision + 1;
    RETURN NEW;
END;
$$;

CREATE OR REPLACE TRIGGER lessons_revision
    BEFORE UPDATE ON lessons
    FOR EACH ROW EXECUTE FUNCTION advance_lesson_revision();

CREATE TABLE IF NOT EXISTS lesson_trigger_events (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    lesson_id bigint NOT NULL REFERENCES lessons(id),
    room text NOT NULL REFERENCES spirits(room),
    session_id text NOT NULL CHECK (btrim(session_id) <> ''),
    fired_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    surface text NOT NULL CHECK (surface IN ('tool', 'prose')),
    tool_name text,
    path text,
    pattern_kind text NOT NULL,
    matched_pattern text NOT NULL,
    urgency text NOT NULL CHECK (urgency IN ('block', 'remind'))
);

-- Existing audit events have no execution turn. Keep their history intact.
ALTER TABLE lesson_trigger_events
    ADD COLUMN IF NOT EXISTS turn_seq bigint CHECK (turn_seq >= 0);

CREATE TABLE IF NOT EXISTS lesson_evaluation_turns (
    room text NOT NULL REFERENCES spirits(room),
    session_id text NOT NULL CHECK (btrim(session_id) <> ''),
    turn_seq bigint NOT NULL CHECK (turn_seq >= 0),
    PRIMARY KEY (room, session_id)
);

ALTER TABLE lesson_trigger_events
    DROP CONSTRAINT IF EXISTS lesson_trigger_events_pattern_kind_check,
    ADD CONSTRAINT lesson_trigger_events_pattern_kind_check
        CHECK (pattern_kind IN ('regex','ast') OR (pattern_kind='surface' AND urgency='remind'));

-- The empty session is the room default. A cleared session shadows that default.
CREATE TABLE IF NOT EXISTS lesson_projects (
    room text NOT NULL REFERENCES spirits(room),
    session_id text NOT NULL,
    project text,
    pinned boolean NOT NULL DEFAULT false,
    shown boolean NOT NULL DEFAULT false,
    PRIMARY KEY (room, session_id)
);
-- Replace the original cascading FK on an existing ledger.
ALTER TABLE lesson_trigger_events
    DROP CONSTRAINT IF EXISTS lesson_trigger_events_lesson_id_fkey,
    ADD CONSTRAINT lesson_trigger_events_lesson_id_fkey
        FOREIGN KEY (lesson_id) REFERENCES lessons(id) ON DELETE RESTRICT;

CREATE OR REPLACE TRIGGER lesson_trigger_events_no_mutation
    BEFORE UPDATE OR DELETE ON lesson_trigger_events
    FOR EACH ROW EXECUTE FUNCTION athanor_reject_mutation();

CREATE OR REPLACE TRIGGER lesson_trigger_events_no_truncate
    BEFORE TRUNCATE ON lesson_trigger_events
    FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation();

CREATE INDEX IF NOT EXISTS lesson_trigger_history
    ON lesson_trigger_events (lesson_id, room, session_id, fired_at DESC);

-- Earlier projections retained namespaced tags only in the source snapshot.
-- Recover them once when installing the predicate, never after a later retag.
DO $install$
BEGIN
    IF to_regprocedure('public.lesson_familiar_tag(text)') IS NOT NULL THEN
        RETURN;
    END IF;
    CREATE FUNCTION public.lesson_familiar_tag(tag text) RETURNS boolean
    LANGUAGE sql IMMUTABLE STRICT AS $tag$
        SELECT tag IN ('familiar-role:shared', 'familiar-role:scout', 'familiar-role:executor',
                       'familiar-role:tester', 'familiar-role:verifier', 'familiar-role:builder')
    $tag$;

    IF to_regclass('public.import_source') IS NOT NULL THEN
        WITH roles AS (
            SELECT doc->>'id' AS old_id, (doc->>'created_at')::timestamptz AS created_at,
                   jsonb_agg(DISTINCT tag) AS tags
            FROM public.import_source
            CROSS JOIN LATERAL jsonb_array_elements_text(doc->'tags') AS t(tag)
            WHERE rel='lessons' AND doc->>'lesson_key'='coding' AND lesson_familiar_tag(tag)
            GROUP BY doc->>'id', doc->>'created_at'
        )
        UPDATE lessons l SET trigger_spec = jsonb_set(coalesce(l.trigger_spec, '{}'), '{tags}',
            coalesce(l.trigger_spec->'tags', '[]') || roles.tags)
        FROM roles WHERE l.family='coding' AND l.slug='legacy-coding-' || roles.old_id
            AND l.created_at=roles.created_at AND l.authority_state='active';
    END IF;
END
$install$;
