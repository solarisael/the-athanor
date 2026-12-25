INSERT INTO anamnesis (id, room, kind, fidelity, activation, active, title, shape, peak, beginning, ramp,
    counsel, verify_note, source_paths, canon_links, tags, body_embedding, embedded_at, meta, created_at, updated_at)
VALUES
    (8001, 'study', 'cycle', 'record', 'wake', true, 'Fog watch', 'Fog hides the marks', 'Lost bearings',
     'First grey morning', 'Sound the horn', 'Wait for the bell', 'Is the horn dry?', '{log/2.md,log/1.md}',
     '{Beacon}', '{fog,"second, tag"}', array_fill(0.5::real, ARRAY[2048])::vector, '2025-07-02Z',
     '{"weather":"fog"}', '2025-07-01 12:00Z', '2025-07-03 12:00Z'),
    (8002, 'house', 'pillar', 'raw-material', 'fork', false, 'Fog watch', NULL, NULL, NULL, 'Keep the light',
     NULL, NULL, '{}', '{}', '{}', NULL, NULL, 'null', '2025-07-01 13:00Z', '2025-07-01 13:00Z'),
    (8003, 'cellar', 'cycle', 'record', 'wake', true, 'Low water', NULL, NULL, NULL, 'Check the cistern',
     NULL, NULL, '{}', '{}', '{}', NULL, NULL, '{}', '2025-07-01 14:00Z', '2025-07-01 14:00Z');

INSERT INTO anamnesis_reps (id, cabinet_id, rep_number, occurred_on, how_it_went, portal_pull, lighter,
    source_path, created_at)
VALUES (8011, 8001, 2, '2025-07-02', 'Horn heard twice.', 'Leave early', 'Dry coat', 'log/2.md', '2025-07-02 12:00Z'),
       (8012, 8001, 1, NULL, 'Horn was wet.', 'Row out', 'Warm tea', NULL, '2025-07-02 13:00Z');

-- 401 is current, 402 superseded and 404 archived. The garden thread points across rooms.
INSERT INTO threads (id, room, thread_key, created_at) VALUES
    (8101, 'study', 'Lights & fog', '2025-08-01Z'),
    (8102, 'garden', 'lights', '2025-08-02Z'),
    (8103, 'study', '  ', '2025-08-03Z'),
    (8104, 'boathouse', 'empty slip', '2025-08-04Z');
INSERT INTO thread_events (id, thread_id, memory_id, created_at) VALUES
    (8203, 8101, 402, '2025-08-05Z'), (8202, 8101, 401, '2025-08-06Z'), (8201, 8101, 404, '2025-08-07Z'),
    (8211, 8102, 401, '2025-08-08Z'), (8212, 8102, 406, '2025-08-09Z'), (8221, 8103, 401, '2025-08-10Z');
INSERT INTO memory_thread_refs (id, event_id, lines_start, lines_end, context, created_at) VALUES
    (8301, 8202, 3, 9, 'the second flash', '2025-08-11Z'), (8302, 8202, NULL, NULL, NULL, '2025-08-12Z'),
    (8303, 8211, 1, 2, 'other room', '2025-08-13Z');
INSERT INTO thread_event_links (thread_id, previous_event_id, next_event_id, created_at) VALUES
    (8101, 8203, 8202, '2025-08-14Z'), (8101, 8202, 8201, '2025-08-15Z'), (8102, 8211, 8212, '2025-08-16Z');
-- This departed membership holds a higher ID than any active one.
INSERT INTO thread_event_archive (event_id, thread_id, memory_id, joined_at, previous_memory_id,
    next_memory_ids, refs, archived_at, archived_by, reason)
VALUES (8999, 8101, 406, '2025-08-17Z', 402, '{404,401}', '[{"context":"tide table"}]', '2025-08-18Z',
        'former keeper', 'joined by mistake'),
       (8222, 8103, 406, '2025-08-17Z', NULL, '{}', '[]', '2025-08-18Z', NULL, 'nameless thread');

-- Consumed IDs and uncalled restarts must both survive the transplant.
SELECT setval(pg_get_serial_sequence('anamnesis','id'), 9401, true);
SELECT setval(pg_get_serial_sequence('anamnesis_reps','id'), 9501, false);
SELECT setval(pg_get_serial_sequence('threads','id'), 9601, true);
