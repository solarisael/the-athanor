-- The old identity admits two families with the same lesson number and title.
INSERT INTO lessons(lesson_key, id, scope, project, title, lesson, condition, trigger_scope,
                    language_keys, interrupt_mode, repeat_cooldown_secs, tags, stage)
VALUES ('coding', 3001, 'study', NULL, 'Watch the tide', 'Check the tide before writing.',
        '{tide,ebb}', '{tool:write,tool:edit}', '{rust}', 'remind', 30, '{timing,familiar-role:reader,familiar-role:scout}', '{}'),
       ('project', 3001, 'project', 'tidebook', 'Watch the tide', 'Use the tidebook.',
        '{chart}', '{text}', '{}', NULL, NULL, '{}', '{}'),
       ('audio', 3002, 'house', NULL, 'Check the level', 'Listen before mixing.',
        '{}', '{}', '{}', NULL, NULL, '{}', '{mixing}'),
       ('coding', 3003, 'house', NULL, 'Mark the shoals', 'Chart the shoals before dispatch.',
        '{shoal}', '{"tool:edit(**/*.{ts,tsx,wgsl})",tool:familiar_dispatch,"tool:edit tool:write"," tool: read "}',
        '{typescript,tsx,wgsl,powershell,nix}', NULL, NULL, '{}', '{}');

INSERT INTO lesson_trigger_events(id, lesson_key, lesson_id, room, session_id, surface, tool_name,
                                  path, pattern_kind, matched_pattern, urgency, fired_at)
VALUES (3010, 'coding', 3001, 'study', 'session-03', 'tool', 'write', 'tide.rs',
        'regex', 'ebb', 'remind', '2026-04-01 01:00Z'),
       (3011, 'project', 3001, 'study', 'session-03', 'prose', NULL, NULL,
        'regex', 'chart', 'block', '2026-04-01 02:00Z'),
       (3012, 'coding', 3001, 'study', 'session-04', 'tool', 'edit', 'tide.rs',
        'regex', NULL, 'remind', '2026-04-02 01:00Z');

INSERT INTO orihon(room, seq, turn_no, session_id, harness, source_session, source_id, parent_user_id,
                   kind, speaker, text, fold_text, source_time, said_at, written_at, content_digest)
VALUES ('study', 0, 0, 'session-03', 'omp', 'session-03', 'page-03', NULL,
        'user', 'reader', 'Check the tide.', NULL, '2026-04-01T00:00:00Z', '2026-04-01 00:00Z',
        '2026-04-01 00:01Z', 'ededbccee5452b25bf1c678347e7efe19d1e0d641d6eb43ef096f578437a1133'),
       ('study', 1, 0, 'session-03', 'omp', 'session-03', 'tool-03', 'page-03',
        'tool', 'study', 'Observed tide.', 'Maré alta.', '2026-04-01T00:02:00Z', '2026-04-01 00:02Z',
        '2026-04-01 00:03Z', 'b3b23f41a7315ca953228ac08967776bd6c88eef317dc469e30770916c97cb5a');

INSERT INTO orihon_units(room, unit, seq, part, parts, byte_start, byte_end, semantic, record_digest, digest)
SELECT room, unit, seq, part, parts, lo, hi, fold_text IS NOT NULL, content_digest, digest
FROM orihon JOIN (VALUES
    (0, 0, 0, 1, 0, 15, 'ededbccee5452b25bf1c678347e7efe19d1e0d641d6eb43ef096f578437a1133'),
    (1, 1, 0, 2, 0, 6, '6f2f8104c02b7e8ae141d9255678bc0845d3589bc3d622840d5158498d9ff545'),
    (2, 1, 1, 2, 6, 11, '2570bf9eac88f7371a1479229bce0002e332befc1649c3a6fa7301540283c225')
) AS chunks(unit, seq, part, parts, lo, hi, digest) USING (seq)
WHERE room = 'study' ORDER BY unit;

-- These source identities and dates are legal in the old ledger.
INSERT INTO orihon(room, seq, turn_no, session_id, harness, source_session, source_id,
                   kind, speaker, text, source_time, said_at, written_at, content_digest)
SELECT 'garden', n, n, 'garden-session', 'omp', pane, source,
       'user', 'reader', 'tide', at, at::timestamptz, '2026-04-01 00:03Z', encode(sha256('tide'), 'hex')
FROM (VALUES (0, U&'\200B', 'plain', '2026-04-01 00:00Z'),
             (1, 'visible', U&'\00A0\200D', '2026-04-01 00:00Z'),
             (2, 'visible', 'never', 'infinity'),
             (3, 'visible', 'later', '10000-01-01 00:00Z'),
             (4, 'a:b', 'c', '2026-04-01 00:00Z'),
             (5, 'a', 'b:c', '2026-04-01 00:00Z'),
             (6, 'a', 'b', '2026-04-01 00:00Z'),
             (7, 'a', 'b:legacy-6', '2026-04-01 00:00Z')) AS cases(n, pane, source, at)
ORDER BY n;

INSERT INTO orihon_units(room, unit, seq, part, parts, byte_start, byte_end, semantic, record_digest, digest)
SELECT room, seq, seq, 0, 1, 0, 4, false, content_digest, content_digest
FROM orihon WHERE room = 'garden' ORDER BY seq;

INSERT INTO orihon_nodes(room, level, idx, text, method, source_digest, digest, built_at)
VALUES ('study', 0, 0, 'Check the tide.', 'verbatim',
        'ededbccee5452b25bf1c678347e7efe19d1e0d641d6eb43ef096f578437a1133',
        '5c2c9bc60cb5b94149987ca45c867338ddeb4e9eaaabff8232962620be68dfc5', '2026-04-01 00:04Z'),
       ('study', 0, 1, 'Maré ', 'verbatim',
        '6f2f8104c02b7e8ae141d9255678bc0845d3589bc3d622840d5158498d9ff545',
        '53a35bb402d833b6352a7c525b3432b4dd3710226264e67975dd6a8e5313a2a2', '2026-04-01 00:05Z'),
       ('study', 1, 0, 'Check the tide. Maré', 'joined',
        'afc6240af9b126ec54c27d6a6582e1407942fdb983400ba12a6a434f09175f54',
        '4c7e49f389b3d3ad1296a36cb94503cfa0dba501b95fc56915b96f40533de1cf', '2026-04-01 00:06Z');

INSERT INTO insula.transitions(event_id, writer_id, writer_sequence, house_id, room, spirit, session_id,
                               machine, subject_id, from_state, event, to_state, observed_at)
VALUES ('00000000-0000-4000-8000-000000003001', '00000000-0000-4000-8000-000000003010', 1,
        'harbor', 'study', 'study', 'session-03', 'tide', 'gauge:7', 'low', 'rise', 'high', '2026-04-01 23:30-03'),
       ('00000000-0000-4000-8000-000000003002', '00000000-0000-4000-8000-000000003010', 2,
        'bay', 'study', 'study', 'session-03', 'tide', 'gauge:8', 'low', 'rise', 'high', '2026-04-01 23:30-03');

INSERT INTO insula.transitions_daily(day, house_id, machine, from_state, event, to_state, transition_count)
VALUES ('2026-04-02', 'harbor', 'tide', 'low', 'rise', 'high', 4),
       ('2026-02-01', 'harbor', 'tide', 'low', 'rise', 'high', 9);
