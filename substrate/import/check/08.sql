DO $$ BEGIN
IF NOT EXISTS (SELECT FROM anamnesis WHERE id = 8001 AND room = 'study' AND kind = 'cycle'
        AND fidelity = 'record' AND activation = 'wake' AND active AND title = 'Fog watch'
        AND shape = 'Fog hides the marks' AND peak = 'Lost bearings' AND beginning = 'First grey morning'
        AND ramp = 'Sound the horn' AND counsel = 'Wait for the bell' AND verify_note = 'Is the horn dry?'
        AND source_paths = '{log/2.md,log/1.md}' AND canon_links = '{Beacon}' AND tags = '{fog,"second, tag"}'
        AND meta = '{"weather":"fog"}' AND created_at = '2025-07-01 12:00Z' AND updated_at = '2025-07-03 12:00Z')
    OR NOT EXISTS (SELECT FROM anamnesis WHERE id = 8002 AND room IS NULL AND kind = 'pillar'
        AND fidelity = 'raw-material' AND NOT active AND meta = 'null')
    OR NOT EXISTS (SELECT FROM anamnesis JOIN spirits USING (room)
        WHERE id = 8003 AND room = 'cellar' AND status = 'retired' AND verify_note IS NULL) THEN
    RAISE EXCEPTION 'Cabinet drawer, commons or unrostered room changed';
END IF;

IF (SELECT array_agg(concat_ws('|', id, cabinet_id, rep_number, coalesce(occurred_on::text, 'undated'),
            how_it_went, portal_pull, lighter, coalesce(source_path, 'unsourced'), created_at AT TIME ZONE 'UTC')
            ORDER BY id) FROM anamnesis_reps) IS DISTINCT FROM ARRAY[
        '8011|8001|2|2025-07-02|Horn heard twice.|Leave early|Dry coat|log/2.md|2025-07-02 12:00:00',
        '8012|8001|1|undated|Horn was wet.|Row out|Warm tea|unsourced|2025-07-02 13:00:00'] THEN
    RAISE EXCEPTION 'Cabinet repetition changed';
END IF;

IF EXISTS (
    (SELECT id, room, thread_key, created_at FROM memory_threads
     EXCEPT VALUES (8101::bigint, 'study', 'Lights & fog', '2025-08-01Z'::timestamptz),
        (8102, 'garden', 'lights', '2025-08-02Z'), (8104, 'boathouse', 'empty slip', '2025-08-04Z'))
    ) OR (SELECT count(*) FROM memory_threads) <> 3
    OR NOT EXISTS (SELECT FROM spirits WHERE room = 'boathouse' AND status = 'retired') THEN
    RAISE EXCEPTION 'thread identity or room changed';
END IF;

IF EXISTS (
    SELECT id, thread_id, memory_id, created_at FROM memory_thread_members
    EXCEPT VALUES (8203::bigint, 8101::bigint, 402::bigint, '2025-08-05Z'::timestamptz),
        (8202, 8101, 401, '2025-08-06Z'), (8201, 8101, 404, '2025-08-07Z')
    ) OR (SELECT count(*) FROM memory_thread_members) <> 3
    OR (SELECT count(*) FROM memory_thread_refs) <> 2
    OR NOT EXISTS (SELECT FROM memory_thread_refs WHERE id = 8301 AND member_id = 8202
        AND lines_start = 3 AND lines_end = 9 AND context = 'the second flash' AND created_at = '2025-08-11Z')
    OR NOT EXISTS (SELECT FROM memory_thread_refs WHERE id = 8302 AND member_id = 8202
        AND lines_start IS NULL AND lines_end IS NULL AND context IS NULL)
    OR (SELECT array_agg((previous_member_id, next_member_id)::text ORDER BY created_at)
        FROM memory_thread_links WHERE thread_id = 8101) IS DISTINCT FROM ARRAY['(8203,8202)', '(8202,8201)']
    OR (SELECT count(*) FROM memory_thread_links) <> 2 THEN
    RAISE EXCEPTION 'thread membership, reference or order changed';
END IF;

IF (SELECT count(*) FROM memory_thread_archive) <> 1
    OR NOT EXISTS (SELECT FROM memory_thread_archive WHERE member_id = 8999 AND thread_id = 8101
        AND memory_id = 406 AND joined_at = '2025-08-17Z' AND previous_memory_id = 402
        AND next_memory_ids = '{404,401}' AND refs = '[{"context":"tide table"}]'
        AND archived_at = '2025-08-18Z' AND archived_by = 'former keeper' AND reason = 'joined by mistake')
    OR (SELECT last_value FROM memory_thread_members_id_seq) <> 9000 THEN
    RAISE EXCEPTION 'departed membership changed or its ID can be reused';
END IF;

IF (SELECT array_agg(rel || ':' || coalesce(doc->>'id', doc->>'event_id', doc->>'next_event_id')
            ORDER BY rel COLLATE "C", doc->>'id')
    FROM import_archive WHERE rel IN ('anamnesis', 'anamnesis_reps', 'threads', 'thread_events',
        'memory_thread_refs', 'thread_event_links', 'thread_event_archive')) IS DISTINCT FROM ARRAY[
        'anamnesis:8001', 'memory_thread_refs:8303', 'thread_event_archive:8222', 'thread_event_links:8212',
        'thread_events:8211', 'thread_events:8212', 'thread_events:8221', 'threads:8103'] THEN
    RAISE EXCEPTION 'excluded Cabinet or thread rows not explained exactly';
END IF;
END $$;
