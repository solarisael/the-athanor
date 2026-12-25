-- The House's shared drawers have no room in v1. Every other drawer follows its room's alias.
INSERT INTO anamnesis (id, room, kind, fidelity, activation, active, title, shape, peak, beginning,
    ramp, counsel, verify_note, source_paths, canon_links, tags, meta, created_at, updated_at)
SELECT d.id, pg_temp.import_room(nullif(d.room, 'house')), d.kind, d.fidelity, d.activation, d.active,
       d.title, d.shape, d.peak, d.beginning, d.ramp, d.counsel, d.verify_note, d.source_paths,
       d.canon_links, d.tags,
       -- jsonb_populate_record reads a stored JSON null as SQL NULL.
       coalesce(d.meta, 'null'), d.created_at, d.updated_at
FROM legacy l CROSS JOIN LATERAL jsonb_populate_record(NULL::anamnesis, l.doc) d
WHERE l.rel = 'anamnesis';

INSERT INTO anamnesis_reps (id, cabinet_id, rep_number, occurred_on, how_it_went, portal_pull,
    lighter, source_path, created_at)
SELECT r.id, r.cabinet_id, r.rep_number, r.occurred_on, r.how_it_went, r.portal_pull,
       r.lighter, r.source_path, r.created_at
FROM legacy l CROSS JOIN LATERAL jsonb_populate_record(NULL::anamnesis_reps, l.doc) r
WHERE l.rel = 'anamnesis_reps';

INSERT INTO import_archive (rel, doc, reason)
SELECT rel, doc, 'Cabinet reads the drawer text; the legacy embedding has no column'
FROM legacy WHERE rel = 'anamnesis' AND doc->>'body_embedding' IS NOT NULL;

INSERT INTO memory_threads (id, room, thread_key, created_at)
SELECT (doc->>'id')::bigint, pg_temp.import_room(doc->>'room'), doc->>'thread_key',
       (doc->>'created_at')::timestamptz
FROM legacy WHERE rel = 'threads' AND btrim(doc->>'thread_key') <> '';

-- Legacy foreign keys never compared the rooms of a thread and its memory.
INSERT INTO memory_thread_members (id, thread_id, memory_id, created_at)
SELECT (l.doc->>'id')::bigint, t.id, m.id, (l.doc->>'created_at')::timestamptz
FROM legacy l
JOIN memory_threads t ON t.id = (l.doc->>'thread_id')::bigint
JOIN memories m ON m.id = (l.doc->>'memory_id')::bigint AND m.room = t.room
WHERE l.rel = 'thread_events';

INSERT INTO memory_thread_refs (id, member_id, lines_start, lines_end, context, created_at)
SELECT (l.doc->>'id')::bigint, e.id, (l.doc->>'lines_start')::integer,
       (l.doc->>'lines_end')::integer, l.doc->>'context', (l.doc->>'created_at')::timestamptz
FROM legacy l JOIN memory_thread_members e ON e.id = (l.doc->>'event_id')::bigint
WHERE l.rel = 'memory_thread_refs';

-- Oldest successor first: each cycle check then starts from a member with few descendants.
INSERT INTO memory_thread_links (thread_id, previous_member_id, next_member_id, created_at)
SELECT p.thread_id, p.id, n.id, (l.doc->>'created_at')::timestamptz
FROM legacy l
JOIN memory_thread_members p ON p.id = (l.doc->>'previous_event_id')::bigint
JOIN memory_thread_members n ON n.id = (l.doc->>'next_event_id')::bigint
WHERE l.rel = 'thread_event_links'
ORDER BY n.id;

INSERT INTO memory_thread_archive (member_id, thread_id, memory_id, joined_at, previous_memory_id,
    next_memory_ids, refs, archived_at, archived_by, reason)
SELECT (l.doc->>'event_id')::bigint, t.id, a.memory_id, a.joined_at, a.previous_memory_id,
       a.next_memory_ids, coalesce(a.refs, 'null'), a.archived_at, a.archived_by, a.reason
FROM legacy l
CROSS JOIN LATERAL jsonb_populate_record(NULL::memory_thread_archive, l.doc) a
JOIN memory_threads t ON t.id = a.thread_id
WHERE l.rel = 'thread_event_archive';

INSERT INTO import_archive (rel, doc, reason)
SELECT rel, doc, 'blank thread key cannot name a v1 thread'
FROM legacy WHERE rel = 'threads' AND btrim(doc->>'thread_key') = ''
UNION ALL
SELECT rel, doc, 'thread and memory do not share a representable room'
FROM legacy WHERE rel = 'thread_events'
    AND NOT EXISTS (SELECT FROM memory_thread_members WHERE id = (doc->>'id')::bigint)
UNION ALL
SELECT rel, doc, 'reference to an excluded thread membership'
FROM legacy WHERE rel = 'memory_thread_refs'
    AND NOT EXISTS (SELECT FROM memory_thread_refs WHERE id = (doc->>'id')::bigint)
UNION ALL
SELECT rel, doc, 'link to an excluded thread membership'
FROM legacy WHERE rel = 'thread_event_links' AND NOT EXISTS (
    SELECT FROM memory_thread_links
    WHERE thread_id = (doc->>'thread_id')::bigint AND next_member_id = (doc->>'next_event_id')::bigint)
UNION ALL
SELECT rel, doc, 'departure from an excluded thread'
FROM legacy WHERE rel = 'thread_event_archive'
    AND NOT EXISTS (SELECT FROM memory_thread_archive WHERE member_id = (doc->>'event_id')::bigint);
