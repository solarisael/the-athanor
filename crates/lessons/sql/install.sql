CREATE TABLE IF NOT EXISTS lesson_trigger_events (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    lesson_id bigint NOT NULL REFERENCES lessons(id) ON DELETE CASCADE,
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

CREATE INDEX IF NOT EXISTS lesson_trigger_history
    ON lesson_trigger_events (lesson_id, room, session_id, fired_at DESC);
