-- A v0.7 lesson number was unique within its family, not across families.
-- Keep the first claimant and assign collisions above the entire old range.
CREATE TEMP TABLE import_lessons ON COMMIT DROP AS
WITH source AS (
    SELECT doc->>'lesson_key' AS family, (doc->>'id')::bigint AS old_id, doc
    FROM legacy WHERE rel = 'lessons'
), ranked AS (
    SELECT *, old_id > 0 AND row_number() OVER (
        PARTITION BY old_id ORDER BY family COLLATE "C"
    ) = 1 AS keep_id
    FROM source WHERE family IN ('coding', 'project', 'writing', 'design', 'audio')
)
SELECT family, old_id,
       CASE WHEN keep_id THEN old_id
            ELSE greatest(max(old_id) OVER (), 0) + count(*) FILTER (WHERE NOT keep_id)
                 OVER (ORDER BY old_id, family COLLATE "C") END AS id,
       doc
FROM ranked;

INSERT INTO import_archive(rel, doc, reason)
SELECT rel, doc, 'lesson family not supported by v1'
FROM legacy s WHERE rel = 'lessons' AND NOT EXISTS (
    SELECT FROM import_lessons l
    WHERE l.family = s.doc->>'lesson_key' AND l.old_id = (s.doc->>'id')::bigint
);

-- Keep slug and familiar role tags and a single slug-valued stage. Keep the
-- original arrays in import_source; never narrow or widen trigger filters.
CREATE FUNCTION pg_temp.lesson_slug(value text) RETURNS boolean
LANGUAGE sql IMMUTABLE STRICT AS $$
    SELECT length(value) <= 128 AND value COLLATE "C" ~ '^[a-z][a-z0-9]*(-[a-z0-9]+)*$'
$$;

-- One legacy scope element can hold several tokens. A NULL element becomes a blank
-- token that validation refuses; dropping it could leave [], which watches every surface.
INSERT INTO lessons(id, family, scope, project, slug, title, body, trigger_spec, created_at, updated_at)
SELECT id, family,
       CASE WHEN doc->>'scope' = 'house' THEN 'house'
            WHEN family = 'project' AND doc->>'scope' = 'project' AND doc->>'project' IS NOT NULL THEN 'house'
            ELSE pg_temp.import_room(doc->>'scope') END,
       doc->>'project', 'legacy-' || family || '-' || replace(old_id::text, '-', 'negative-'),
       doc->>'title', doc->>'lesson',
       nullif(jsonb_strip_nulls(jsonb_build_object(
           'tags', (SELECT jsonb_agg(tag ORDER BY n)
                    FROM jsonb_array_elements_text(doc->'tags') WITH ORDINALITY AS tags(tag, n)
                    WHERE pg_temp.lesson_slug(tag) OR (family='coding' AND lesson_familiar_tag(tag))),
           'stage', CASE WHEN jsonb_array_length(doc->'stage') = 1 AND pg_temp.lesson_slug(doc->'stage'->>0)
                         THEN doc->'stage'->>0 END,
           'trigger', CASE WHEN doc->'condition' <> '[]' OR doc->'ast_condition' <> '[]' THEN
               jsonb_build_object(
                   'condition', doc->'condition', 'ast_condition', doc->'ast_condition',
                   'language_keys', doc->'language_keys',
                   'urgency', coalesce(doc->>'interrupt_mode', 'block'),
                   'repeat_cooldown_secs', doc->'repeat_cooldown_secs',
                   'repeat_cooldown_turns', doc->'repeat_cooldown_turns',
                   'trigger_scope', ARRAY(
                       SELECT CASE WHEN path IS NOT NULL
                                   THEN jsonb_build_object('named_tool_path',
                                            jsonb_build_object('tool', path[1], 'glob', path[2]))
                                   WHEN token LIKE 'tool:_%'
                                   THEN jsonb_build_object('named_tool', substr(token, 6))
                                   ELSE to_jsonb(token) END
                       FROM jsonb_array_elements_text(doc->'trigger_scope') WITH ORDINALITY AS scopes(scope, n),
                            -- v0.7 also read 'tool: write' as one token.
                            regexp_replace(btrim(coalesce(scope, ''), E' \t\n\r\f\x0B') COLLATE "C",
                                           '\mtool:\s+', 'tool:', 'g') AS joined(tokens),
                            regexp_split_to_table(tokens, '\s+') WITH ORDINALITY AS split(token, part),
                            regexp_match(token, '^tool:([a-z][a-z0-9_-]*)\((.+)\)$') AS matched(path)
                       ORDER BY n, part
                   )
               ) END
       )), '{}'::jsonb),
       (doc->>'created_at')::timestamptz, (doc->>'updated_at')::timestamptz
FROM import_lessons;

-- Native fires can lack the exact pattern. Do not invent a match for the
-- append-only v1 ledger or bind a fire to a different family with the same ID.
WITH fires AS (
    SELECT s.doc, l.id AS lesson_id,
           CASE WHEN l.id IS NULL THEN 'lesson family not supported by v1'
                WHEN s.doc->>'matched_pattern' IS NULL THEN 'native fire without an exact matched pattern'
                WHEN btrim(s.doc->>'session_id') = '' THEN 'fire without a session identity' END AS reason
    FROM legacy s LEFT JOIN import_lessons l
      ON l.family = s.doc->>'lesson_key' AND l.old_id = (s.doc->>'lesson_id')::bigint
    WHERE s.rel = 'lesson_trigger_events'
), archived AS (
    INSERT INTO import_archive(rel, doc, reason)
    SELECT 'lesson_trigger_events', doc, reason FROM fires WHERE reason IS NOT NULL
)
INSERT INTO lesson_trigger_events(id, lesson_id, room, session_id, fired_at, surface,
                                  tool_name, path, pattern_kind, matched_pattern, urgency)
OVERRIDING SYSTEM VALUE
SELECT (doc->>'id')::bigint, lesson_id, pg_temp.import_room(doc->>'room'), doc->>'session_id',
       (doc->>'fired_at')::timestamptz, doc->>'surface', doc->>'tool_name', doc->>'path',
       doc->>'pattern_kind', doc->>'matched_pattern', doc->>'urgency'
FROM fires WHERE reason IS NULL;

-- The wire rejects controls and text made up only of Unicode whitespace or zero-width characters.
CREATE FUNCTION pg_temp.orihon_id(value text) RETURNS boolean LANGUAGE sql IMMUTABLE STRICT AS $$
    SELECT value COLLATE "C" !~ '[\u0001-\u001f\u007f-\u009f]'
       AND value COLLATE "C" ~ '[^ \u00a0\u1680\u2000-\u200d\u2028\u2029\u202f\u205f\u3000\ufeff]'
$$;

-- Legacy unit offsets are UTF-8 bytes into the semantic text when present.
-- Insert in dependency order so the organ checks each original digest in place.
WITH records AS (
    SELECT doc->>'room' AS room, (doc->>'seq')::bigint AS seq,
           convert_to(coalesce(doc->>'fold_text', doc->>'text'), 'UTF8') AS body,
           (doc->>'written_at')::timestamptz AS written_at,
           -- A page whose source the archive could not read back stays unattributed. import_source keeps it.
           CASE WHEN pg_temp.lesson_slug(doc->>'harness')
                 AND length(doc->>'source_session') <= 256
                 AND pg_temp.orihon_id(doc->>'source_session') AND pg_temp.orihon_id(doc->>'source_id')
                 AND (doc->>'said_at')::timestamptz >= '0001-01-01 00:00:00Z'::timestamptz
                 AND (doc->>'said_at')::timestamptz < '10000-01-01 00:00:00Z'::timestamptz
           THEN doc END AS origin
    FROM legacy WHERE rel = 'orihon'
), chunks AS (
    SELECT doc->>'room' AS room, (doc->>'seq')::bigint AS seq, (doc->>'unit')::bigint AS unit,
           (doc->>'parts')::integer AS parts, (doc->>'byte_start')::integer AS lo,
           (doc->>'byte_end')::integer AS hi, doc->>'digest' AS digest
    FROM legacy WHERE rel = 'orihon_units'
)
-- A live key has exactly one colon. Split, long or ambiguous records have at least two and a unique unit.
INSERT INTO orihon_units(room, unit_seq, body, sha256, created_at,
                         harness, harness_session_id, source_turn_id, said_at)
SELECT pg_temp.import_room(room), unit, convert_from(substring(body FROM lo + 1 FOR hi - lo), 'UTF8'),
       digest, written_at, origin->>'harness', origin->>'source_session',
       CASE WHEN parts = 1 AND (origin->>'source_session') NOT LIKE '%:%' AND (origin->>'source_id') NOT LIKE '%:%'
                 AND length(origin->>'source_session') + length(origin->>'source_id') < 256
            THEN (origin->>'source_session') || ':' || (origin->>'source_id')
            ELSE left(origin->>'source_session', 100) || ':' || left(origin->>'source_id', 128) || ':legacy-' || unit END,
       (origin->>'said_at')::timestamptz
FROM chunks LEFT JOIN records USING (room, seq)
ORDER BY room, unit;

WITH nodes AS (
    SELECT doc, (doc->>'level')::smallint AS depth, (doc->>'idx')::bigint AS idx
    FROM legacy WHERE rel = 'orihon_nodes'
)
INSERT INTO orihon_nodes(room, level, start_seq, end_seq, summary, sha256, created_at)
SELECT pg_temp.import_room(doc->>'room'), depth, idx << depth, (idx << depth) + ((1::bigint << depth) - 1),
       doc->>'text', doc->>'digest', (doc->>'built_at')::timestamptz
FROM nodes ORDER BY depth, doc->>'room', idx;

-- Claim every event UUID alongside the v1 serial, including identical edges.
WITH events AS (
    SELECT row_number() OVER (ORDER BY (doc->>'observed_at')::timestamptz, (doc->>'event_id')::uuid) AS id, doc
    FROM legacy WHERE rel = 'insula.transitions'
), recorded AS (
    INSERT INTO insula_transitions(id, machine, subject_id, from_state, event_name, to_state, recorded_at)
    SELECT id, doc->>'machine', doc->>'subject_id', doc->>'from_state', doc->>'event',
           doc->>'to_state', (doc->>'observed_at')::timestamptz
    FROM events RETURNING id
)
INSERT INTO insula_transition_houses(transition_id, house_id, event_id)
SELECT id, doc->>'house_id', (doc->>'event_id')::uuid FROM recorded JOIN events USING (id);

-- Daily totals already include the raw events and outlive raw retention.
INSERT INTO insula_transitions_daily(house_id, day, machine, from_state, event_name, to_state, transition_count)
SELECT doc->>'house_id', (doc->>'day')::date, doc->>'machine', doc->>'from_state',
       doc->>'event', doc->>'to_state', (doc->>'transition_count')::bigint
FROM legacy WHERE rel = 'insula.transitions_daily';

INSERT INTO insula_transitions_daily AS daily(house_id, day, machine, from_state, event_name, to_state, transition_count)
SELECT house_id, (recorded_at AT TIME ZONE 'UTC')::date, machine, from_state, event_name, to_state, count(*)
FROM insula_transitions t JOIN insula_transition_houses h ON h.transition_id = t.id
GROUP BY 1, 2, 3, 4, 5, 6
ON CONFLICT (house_id, day, machine, from_state, event_name, to_state)
DO UPDATE SET transition_count = greatest(daily.transition_count, excluded.transition_count);
