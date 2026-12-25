-- The ltree path, not the display name or leaf, identifies a legacy unit.
INSERT INTO units (unit_key, path, label, created_at)
SELECT doc->>'path', (doc->>'path')::ltree, doc->>'display_name', (doc->>'created_at')::timestamptz
FROM legacy WHERE rel = 'units';

INSERT INTO operators (operator_key, display_name, unit_key, elevation, created_at)
SELECT doc->>'key', doc->>'display_name', doc->>'unit', (doc->>'rank')::smallint,
       (doc->>'created_at')::timestamptz
FROM legacy WHERE rel = 'operators';

-- Both writer fields predate mandatory registration. Never assign a unit by inference.
INSERT INTO operators (operator_key, display_name)
SELECT DISTINCT doc->>'operator', doc->>'operator'
FROM legacy
WHERE rel IN ('spirits', 'memories') AND doc->>'operator' IS NOT NULL
ON CONFLICT (operator_key) DO NOTHING;

-- Only room foreign keys need a bridge. Literal scopes reserve their names
-- against alias collisions, but cannot create an active room.
CREATE TEMP TABLE import_rooms (
    source_room text PRIMARY KEY,
    room text UNIQUE,
    needs_spirit boolean NOT NULL,
    roster jsonb
) ON COMMIT DROP;

WITH references_to_rooms(source_room, needs_spirit) AS (
    SELECT doc->>'room', true FROM legacy WHERE rel IN (
        'spirits', 'spirit_texts', 'memories', 'lesson_trigger_events', 'crane_outbox',
        'hallway_allowed_rooms', 'hallway_messages', 'docket.room_capabilities',
        'worker_lifecycle.swarms', 'spell_casts', 'orihon_units', 'orihon_nodes',
        'giga_events', 'giga_candidates', 'threads'
    )
    UNION ALL SELECT nullif(doc->>'room', 'house'), true FROM legacy WHERE rel = 'anamnesis'
    UNION ALL SELECT doc->>'room_key', true FROM legacy WHERE rel = 'room_settings'
    UNION ALL SELECT 'house', true WHERE EXISTS (SELECT FROM legacy WHERE rel = 'design_documents')
    UNION ALL SELECT doc->>'from_room', true FROM legacy WHERE rel = 'hallway_knocks'
    UNION ALL SELECT doc->>'recipient_room', true FROM legacy WHERE rel = 'hallway_knocks'
    UNION ALL SELECT doc->>'claimant_room', true FROM legacy WHERE rel = 'docket.quest_attempts'
    UNION ALL SELECT doc->>'steward_room', true FROM legacy WHERE rel = 'docket.goals'
    UNION ALL SELECT doc->>'settled_by_room', true FROM legacy WHERE rel = 'docket.quest_acceptance_items'
    UNION ALL SELECT doc->>'requester_room', true FROM legacy WHERE rel = 'restart.intents'
    UNION ALL SELECT doc->>'principal', true FROM legacy
              WHERE rel = 'restart.principal_capabilities' AND doc->>'operation_class' <> 'restart_claim'
    UNION ALL SELECT doc->>'scope', doc->>'scope' NOT IN ('house', 'project') FROM legacy WHERE rel = 'lessons'
    UNION ALL SELECT doc->>'scope', false FROM legacy WHERE rel IN ('spellbook_pages', 'spells', 'spell_tier_chains')
    UNION ALL SELECT doc->>'room', false FROM legacy WHERE rel = 'named_entities'
)
INSERT INTO import_rooms (source_room, room, needs_spirit)
SELECT source_room,
       CASE WHEN source_room NOT IN ('house', 'all') AND octet_length(source_room) <= 64
                 AND source_room COLLATE "C" ~ '^[a-z][a-z0-9]*(-[a-z0-9]+)*$' THEN source_room END,
       bool_or(needs_spirit)
FROM references_to_rooms WHERE source_room IS NOT NULL GROUP BY source_room;

-- Allocate aliases after reserving even names that appear only in historical rows.
DO $$
DECLARE
    original text;
    candidate text;
    suffix bigint := 0;
BEGIN
    FOR original IN SELECT source_room FROM import_rooms WHERE room IS NULL AND needs_spirit ORDER BY source_room COLLATE "C" LOOP
        LOOP
            suffix := suffix + 1;
            candidate := 'legacy-' || CASE WHEN original IN ('house','all') THEN original ELSE 'room' END || '-' || suffix;
            EXIT WHEN NOT EXISTS (SELECT FROM import_rooms WHERE room = candidate);
        END LOOP;

        UPDATE import_rooms SET room = candidate WHERE source_room = original;
    END LOOP;
END $$;

CREATE FUNCTION pg_temp.import_room(text) RETURNS text LANGUAGE sql STABLE STRICT AS $$
    SELECT room FROM pg_temp.import_rooms WHERE source_room = $1
$$;

UPDATE import_rooms SET roster = doc FROM legacy
WHERE rel = 'spirits' AND source_room = doc->>'room';

INSERT INTO spirits (room, spirit_name, operator_key, created_at, updated_at)
SELECT room, roster->>'spirit', roster->>'operator',
       (roster->>'summoned_at')::timestamptz, (roster->>'summoned_at')::timestamptz
FROM import_rooms WHERE roster IS NOT NULL;

-- Unrostered rooms have no known owner. Keep them off the active list, with
-- a separate unitless operator that cannot coincide with an imported writer.
WITH unassigned AS (
    INSERT INTO operators (operator_key, display_name)
    SELECT 'legacy-unassigned-' || n, 'Unassigned legacy rooms'
    FROM generate_series(1, (SELECT count(*) + 1 FROM operators)) n
    WHERE EXISTS (SELECT FROM import_rooms WHERE needs_spirit AND roster IS NULL)
      AND NOT EXISTS (SELECT FROM operators WHERE operator_key = 'legacy-unassigned-' || n)
    ORDER BY n LIMIT 1
    RETURNING operator_key
)
INSERT INTO spirits (room, spirit_name, operator_key)
SELECT room, 'Unregistered legacy room: ' || source_room, operator_key
FROM import_rooms CROSS JOIN unassigned WHERE needs_spirit AND roster IS NULL;

-- The v1 status guard requires active insertion followed by retirement.
UPDATE spirits s SET status = 'retired', retired_at = coalesce((r.roster->>'retired_at')::timestamptz, now())
FROM import_rooms r WHERE r.room = s.room AND (r.roster IS NULL OR r.roster->>'retired_at' IS NOT NULL);

-- latest_text reads by descending id, not timestamp. Keep previous occupants'
-- revisions distinct from the current occupant's readable document kinds.
INSERT INTO spirit_texts (room, doc_kind, body, sha256, created_at)
SELECT r.room,
       CASE WHEN r.roster->>'spirit' = doc->>'spirit' THEN doc->>'kind'
            ELSE 'legacy:' || (doc->>'kind') || ':' || (doc->>'spirit') END,
       doc->>'body', doc->>'sha256', (doc->>'created_at')::timestamptz
FROM legacy JOIN import_rooms r ON r.source_room = doc->>'room'
WHERE rel = 'spirit_texts'
ORDER BY r.room COLLATE "C", (doc->>'spirit') COLLATE "C", doc->>'kind', (doc->>'revision')::integer;

INSERT INTO room_settings (room, key, value_json, updated_at)
SELECT pg_temp.import_room(doc->>'room_key'), doc->>'key', doc->'value', (doc->>'updated_at')::timestamptz
FROM legacy WHERE rel = 'room_settings';

-- Commons stays literal even when historical room FKs need a house alias.
CREATE FUNCTION pg_temp.import_scope(text) RETURNS text LANGUAGE sql STABLE STRICT AS $$
    SELECT coalesce(CASE WHEN $1 <> 'house' THEN pg_temp.import_room($1) END, $1)
$$;

INSERT INTO spellbook_pages (scope_key, body_json, updated_at)
SELECT pg_temp.import_scope(doc->>'scope'), doc->'page', (doc->>'updated_at')::timestamptz
FROM legacy WHERE rel = 'spellbook_pages';
