DO $$
BEGIN
    IF EXISTS (
        SELECT FROM lessons WHERE rule IS NOT NULL OR authority_state IS DISTINCT FROM 'active'
            OR superseded_by IS NOT NULL OR archived_at IS NOT NULL
    ) THEN RAISE EXCEPTION 'legacy lessons acquired an invented rule or inactive state'; END IF;

    IF NOT EXISTS (
        SELECT FROM lessons l JOIN lesson_trigger_events e ON e.lesson_id = l.id
        WHERE l.id = 3001 AND l.family = 'coding' AND l.scope = 'study' AND l.project IS NULL
          AND l.title = 'Watch the tide' AND l.body = 'Check the tide before writing.'
          AND l.trigger_spec = '{"tags":["timing","familiar-role:scout"],"trigger":{
              "condition":["tide","ebb"],"ast_condition":[],"language_keys":["rust"],
              "trigger_scope":[{"named_tool":"write"},{"named_tool":"edit"}],
              "urgency":"remind","repeat_cooldown_secs":30}}'::jsonb
          AND e.id = 3010 AND e.room = 'study' AND e.session_id = 'session-03'
          AND e.surface = 'tool' AND e.tool_name = 'write' AND e.path = 'tide.rs'
          AND e.matched_pattern = 'ebb' AND e.urgency = 'remind' AND e.fired_at = '2026-04-01 01:00Z'
    ) THEN RAISE EXCEPTION 'coding lesson, typed trigger or original fire changed'; END IF;

    IF NOT EXISTS (
        SELECT FROM lessons l JOIN lesson_trigger_events e ON e.lesson_id = l.id
        WHERE l.family = 'project' AND l.id > 3003 AND l.scope = 'house' AND l.project = 'tidebook'
          AND l.body = 'Use the tidebook.' AND l.trigger_spec #>> '{trigger,urgency}' = 'block'
          AND l.trigger_spec #> '{trigger,trigger_scope}' = '["text"]'::jsonb
          AND e.id = 3011 AND e.surface = 'prose' AND e.matched_pattern = 'chart'
          AND e.tool_name IS NULL AND e.path IS NULL
    ) OR NOT EXISTS (
        SELECT FROM lessons WHERE id = 3002 AND family = 'audio' AND trigger_spec = '{"stage":"mixing"}'::jsonb
    ) THEN RAISE EXCEPTION 'lesson ID collision crossed families or lost audio stage'; END IF;

    IF NOT EXISTS (
        SELECT FROM lessons WHERE id = 3003 AND family = 'coding' AND scope = 'house'
          AND trigger_spec = '{"trigger":{
              "condition":["shoal"],"ast_condition":[],
              "language_keys":["typescript","tsx","wgsl","powershell","nix"],
              "trigger_scope":[{"named_tool_path":{"tool":"edit","glob":"**/*.{ts,tsx,wgsl}"}},
                               {"named_tool":"familiar_dispatch"},
                               {"named_tool":"edit"},{"named_tool":"write"},{"named_tool":"read"}],
              "urgency":"block"}}'::jsonb
    ) THEN RAISE EXCEPTION 'path, underscored or space-separated tool scopes changed or lost their order'; END IF;

    IF EXISTS (SELECT FROM lesson_trigger_events WHERE id = 3012) OR NOT EXISTS (
        SELECT FROM import_archive WHERE rel = 'lesson_trigger_events' AND doc->>'id' = '3012'
          AND doc->'matched_pattern' = 'null'::jsonb AND reason <> ''
    ) THEN RAISE EXCEPTION 'native fire lost or assigned an invented match'; END IF;

    IF (SELECT array_agg(body ORDER BY unit_seq) FROM orihon_units WHERE room = 'study')
        IS DISTINCT FROM ARRAY['Check the tide.', 'Maré ', 'alta.'] OR NOT EXISTS (
        SELECT FROM orihon_units WHERE room = 'study' AND unit_seq = 2 AND created_at = '2026-04-01 00:03Z'
    ) THEN RAISE EXCEPTION 'Orihon unit order, semantic UTF-8 spans or record timestamp changed'; END IF;

    IF (SELECT array_agg((harness, harness_session_id, source_turn_id, said_at)::text ORDER BY unit_seq)
        FROM orihon_units WHERE room = 'study')
        IS DISTINCT FROM (SELECT array_agg(('omp', 'session-03', turn, said::timestamptz)::text ORDER BY turn_no)
        FROM (VALUES (0, 'session-03:page-03', '2026-04-01 00:00Z'),
                     (1, 'session-03:tool-03:legacy-1', '2026-04-01 00:02Z'),
                     (2, 'session-03:tool-03:legacy-2', '2026-04-01 00:02Z')) AS expected(turn_no, turn, said))
    THEN RAISE EXCEPTION 'Orihon turn lost its harness, session, source or original time'; END IF;

    IF (SELECT array_agg(source_turn_id ORDER BY unit_seq) FROM orihon_units WHERE room = 'garden')
        IS DISTINCT FROM ARRAY[NULL, NULL, NULL, NULL, 'a:b:c:legacy-4', 'a:b:c:legacy-5', 'a:b', 'a:b:legacy-6:legacy-7']
        OR EXISTS (SELECT FROM orihon_units WHERE room = 'garden' AND unit_seq < 4
                   AND num_nonnulls(harness, harness_session_id, said_at) > 0)
    THEN RAISE EXCEPTION 'Legacy source identities collided or unrepresentable origins entered the archive'; END IF;

    IF NOT EXISTS (
        SELECT FROM orihon_nodes WHERE room = 'study' AND level = 1 AND start_seq = 0 AND end_seq = 1
          AND summary = 'Check the tide. Maré' AND created_at = '2026-04-01 00:06Z'
          AND sha256 = '4c7e49f389b3d3ad1296a36cb94503cfa0dba501b95fc56915b96f40533de1cf'
    ) THEN RAISE EXCEPTION 'Orihon fold lost its source span, summary or identity'; END IF;

    IF EXISTS (
        SELECT * FROM (VALUES ('harbor', '00000000-0000-4000-8000-000000003001'::uuid, 'gauge:7'),
                              ('bay', '00000000-0000-4000-8000-000000003002'::uuid, 'gauge:8')) AS expected
        EXCEPT SELECT house_id, event_id, subject_id FROM insula_transitions t
        JOIN insula_transition_houses h ON h.transition_id = t.id
        WHERE machine = 'tide' AND from_state = 'low' AND event_name = 'rise' AND to_state = 'high'
          AND recorded_at = '2026-04-02 02:30Z'
    ) THEN RAISE EXCEPTION 'Insula transition provenance or edge changed'; END IF;

    IF EXISTS (
        SELECT * FROM (VALUES ('harbor', DATE '2026-04-02', 4), ('harbor', DATE '2026-02-01', 9),
                              ('bay', DATE '2026-04-02', 1)) AS expected
        EXCEPT SELECT house_id, day, transition_count FROM insula_transitions_daily
        WHERE machine = 'tide' AND from_state = 'low' AND event_name = 'rise' AND to_state = 'high'
    ) THEN RAISE EXCEPTION 'Insula daily counts lost retention, crossed houses or double-counted events'; END IF;
END $$;
