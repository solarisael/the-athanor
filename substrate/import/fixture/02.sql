INSERT INTO memories (id, room, operator, scope, type, title, source_path, body, date, superseded_by, archived_at, created_at)
VALUES
    (401, 'study', 'reader', 'private', 'memory', 'lighthouse', 'coast/new.md',
     'The lighthouse flashes twice.', '2025-04-02', NULL, NULL, '2025-04-03 12:00Z'),
    (402, 'study', NULL, 'company', 'memory', NULL, 'coast/old.md',
     'The lighthouse flashes once.', NULL, 401, NULL, '2025-04-01 12:00Z'),
    (403, 'study', 'reader', 'private', 'paper-boat', 'Crossing', 'db-only/paper-boats/study/403.md',
     'Continue the crossing.', NULL, NULL, NULL, '2025-04-04 12:00Z'),
    (404, 'study', 'reader', 'up', 'memory', 'Chart', 'coast/chart.md',
     'The crossing is closed.', NULL, NULL, '2025-04-07 10:00Z', '2025-04-03 10:00Z'),
    (405, 'study', NULL, 'company', 'memory', 'First survey', 'coast/survey.md',
     'The tower was dark.', NULL, 402, NULL, '2025-03-15 12:00Z'),
    (406, 'study', 'reader', 'private', 'memory', 'Schedule', 'coast/hours.md',
     'The interval is five seconds.', NULL, NULL, NULL, '2025-04-05 12:00Z'),
    (407, 'study', NULL, 'company', 'memory', 'Public notice', 'coast/public.md',
     'The tower opens at dawn.', NULL, NULL, NULL, '2025-04-02 12:00Z'),
    -- The House's shared pool, beside another room's rows of the same scopes.
    (408, 'house', NULL, 'company', 'memory', 'Harbour rule', 'coast/rule.md',
     'Every keeper logs the foghorn.', NULL, NULL, NULL, '2025-04-06 12:00Z'),
    (409, 'house', 'former', 'private', 'memory', 'Gardener''s note', 'coast/note.md',
     'The foghorn needs oil.', NULL, NULL, NULL, '2025-04-06 13:00Z'),
    (410, 'garden', NULL, 'company', 'memory', 'Seed list', 'garden/seeds.md',
     'Foghorn lilies in spring.', NULL, NULL, NULL, '2025-04-06 14:00Z');

INSERT INTO memory_amendments (older_id, newer_id, changed, keeps, created_by, created_at)
VALUES (401, 406, 'Five seconds between flashes.', 'The count stands.', 'reader', '2025-04-05 12:01Z'),
       (407, 406, 'Private timetable.', NULL, 'reader', '2025-04-05 12:02Z');

INSERT INTO memory_chunks (id, memory_id, chunk_index, body, body_embedding, char_start, char_end)
VALUES
    (2101, 401, 1, 'flashes twice.', array_fill(0.125::real, ARRAY[2048])::vector, 15, 29),
    (2102, 401, 0, 'The lighthouse ', (ARRAY[-0.5, 0.25]::real[] || array_fill(0::real, ARRAY[2046]))::vector, 0, 15),
    (2103, 402, 0, 'The lighthouse flashes once.', NULL, 0, 28);

INSERT INTO named_entities (id, room, subject, scope, min_elevation, name, kind, summary, authority, superseded_by, updated_at)
VALUES
    (2201, 'study', 'reader', 'up', 3, 'Beacon', 'place', 'On the north shore', 'active', NULL, '2025-05-01 10:00Z'),
    (2202, 'study', 'reader', 'up', 3, 'Beacon', 'place', 'Near the channel', 'superseded', 2201, '2025-04-01 10:00Z'),
    (2203, 'house', NULL, 'company', NULL, 'Port', 'place', 'Retired berth', 'archived', NULL, '2025-03-01 10:00Z'),
    (2204, 'house', NULL, 'company', NULL, 'Quay', 'place', 'Old pier', 'active', NULL, '2025-03-02 10:00Z'),
    (2205, 'house', NULL, 'company', NULL, 'QUAY', 'place', 'New pier', 'active', NULL, '2025-03-03 10:00Z');

INSERT INTO design_documents (id, system, doc_type, name, "values", body, provenance, tags, superseded_by)
VALUES
    (2301, 'coast', 'token', 'Lantern glow', '{"strength":2}', 'Double flash', '{"source":"chart"}', '{light}', NULL),
    (2302, 'coast', 'token', 'Lantern glow', '{"strength":1}', 'Single flash', '{}', '{}', 2301);
