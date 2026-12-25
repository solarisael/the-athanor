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
