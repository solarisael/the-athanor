ALTER TABLE lessons ADD COLUMN IF NOT EXISTS revision bigint NOT NULL DEFAULT 1;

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
    pattern_kind text NOT NULL CHECK (pattern_kind IN ('regex', 'ast')),
    matched_pattern text NOT NULL,
    urgency text NOT NULL CHECK (urgency IN ('block', 'remind'))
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
            AND l.created_at=roles.created_at;
    END IF;
END
$install$;
