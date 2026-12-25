-- v0.7 stored pointers to a separate ledger. Only a complete, hash-verified
-- window can enter the v1 claim path or serve as evidence for a candidate.
CREATE TEMP TABLE import_giga_events ON COMMIT DROP AS
SELECT doc->>'event_id' AS old_id, nextval('giga_events_event_id_seq') AS event_id,
       doc->>'room' AS old_room, pg_temp.import_room(doc->>'room') AS room,
       doc->>'session_id' AS session_id, (doc->>'attempt_count')::int AS attempts,
       CASE doc->>'queue_state' WHEN 'succeeded' THEN 'done' WHEN 'failed' THEN 'dead_letter'
            WHEN 'running' THEN 'leased' ELSE 'pending' END AS state, doc
FROM legacy WHERE rel = 'giga_events' AND doc->>'room' IS NOT NULL
ORDER BY (doc->>'created_at')::timestamptz, doc->>'event_id';
ALTER TABLE import_giga_events ADD PRIMARY KEY (old_id);

CREATE TEMP TABLE import_giga_sources ON COMMIT DROP AS
WITH pages AS (
    SELECT doc->>'room' AS room, doc->>'source_session' AS session_id, doc->>'source_id' AS source_id,
           CASE doc->>'kind' WHEN 'user' THEN 'user' WHEN 'talk' THEN 'assistant' END AS role,
           doc->>'text' AS body
    FROM legacy WHERE rel = 'orihon' AND doc->>'kind' IN ('user', 'talk')
      AND NOT (doc->>'redacted')::boolean AND NOT (doc->>'truncated')::boolean
      AND octet_length(doc->>'text') <= 16384 AND doc->>'text' ~ '[^[:space:]]'
), identities AS (
    SELECT doc->>'room' AS room, doc->>'session_id' AS session_id, doc->>'source_id' AS source_id, doc
    FROM legacy WHERE rel = 'giga_turn_identities'
)
SELECT e.old_id, s.doc->>'source_id' AS source_id, (s.doc->>'source_ordinal')::int AS ordinal,
       s.doc->>'source_role' AS role, s.doc->>'content_hash' AS digest, p.body,
       count(*) OVER (PARTITION BY e.old_room, e.session_id, s.doc->>'source_id') AS uses,
       i.doc AS identity_doc
FROM legacy s JOIN import_giga_events e ON e.old_id = s.doc->>'event_id'
LEFT JOIN pages p ON p.room = e.old_room AND p.session_id = e.session_id
    AND p.source_id = s.doc->>'source_id' AND p.role = s.doc->>'source_role'
    AND s.doc->>'source_type' = 'turn' AND coalesce(s.doc->>'scope_room', e.old_room) = e.old_room
    AND encode(sha256(convert_to(p.body, 'UTF8')), 'hex') = s.doc->>'content_hash'
LEFT JOIN identities i ON i.room = e.old_room AND i.session_id = e.session_id
    AND i.source_id = s.doc->>'source_id'
WHERE s.rel = 'giga_event_sources';

WITH captures AS (
    SELECT old_id, jsonb_agg(jsonb_build_object('id', source_id, 'role', role,
           'sha256', digest, 'text', body) ORDER BY ordinal) AS payload
    FROM import_giga_sources GROUP BY old_id
    HAVING count(*) BETWEEN 1 AND 8 AND count(*) = count(DISTINCT source_id)
       AND bool_and(body IS NOT NULL AND octet_length(source_id) BETWEEN 1 AND 256
           AND source_id ~ '[^[:space:]]' AND CASE WHEN identity_doc IS NULL THEN uses = 1
               ELSE (identity_doc->>'event_id' = old_id AND identity_doc->>'content_hash' = digest
                     AND identity_doc->>'source_role' = role) IS TRUE END)
)
INSERT INTO giga_events(event_id, room, source_kind, payload, capture_session, capture_key, created_at, updated_at)
SELECT e.event_id, e.room, e.doc->>'event_type', coalesce(c.payload, e.doc), e.session_id,
       CASE WHEN c.payload IS NOT NULL THEN e.old_id END,
       (e.doc->>'created_at')::timestamptz, (e.doc->>'updated_at')::timestamptz
FROM import_giga_events e LEFT JOIN captures c ON c.old_id = e.old_id
    AND e.doc->>'event_type' = 'conversation_window' AND (e.state = 'pending' OR e.attempts > 0)
    AND e.doc->>'waiting_since' IS NULL
    AND (e.state <> 'pending' OR (e.doc->>'available_at')::timestamptz <= now());

-- Replay bounded claims in batches. The organ creates and closes each attempt;
-- restore the original clock readings and expiry outcomes after settlement.
DO $$
BEGIN
    FOR n IN 1..(SELECT coalesce(max(greatest(attempts, 1)), 0) FROM import_giga_events) LOOP
        UPDATE giga_events e SET queue_state = 'leased', attempts = least(n, x.attempts),
               lease_nonce = gen_random_uuid(),
               lease_until = coalesce((x.doc->>'lease_expires_at')::timestamptz, now())
        FROM import_giga_events x WHERE e.event_id = x.event_id
          AND (x.attempts >= n OR (n = 1 AND x.state <> 'pending'));

        UPDATE giga_events e SET queue_state = CASE WHEN x.attempts > n THEN 'pending' ELSE x.state END,
               lease_nonce = NULL, lease_until = NULL
        FROM import_giga_events x WHERE e.event_id = x.event_id AND e.queue_state = 'leased'
          AND (x.attempts > n OR x.state <> 'leased');
    END LOOP;
END $$;

CREATE TEMP TABLE import_giga_attempts ON COMMIT DROP AS
SELECT a.doc, e.event_id, (a.doc->>'attempt_count')::int AS attempt
FROM legacy a JOIN import_giga_events e ON a.doc->>'event_id' = e.old_id
WHERE a.rel = 'giga_event_attempts' AND a.doc->>'replay_count' = e.doc->>'replay_count'
  AND (a.doc->>'attempt_count')::int <= e.attempts AND a.doc->>'room' = e.old_room
  AND ((a.doc->>'finished_at' IS NULL) = (a.doc->>'outcome' IS NULL))
  AND ((a.doc->>'outcome' IS NULL) = (e.state = 'leased' AND (a.doc->>'attempt_count')::int = e.attempts));

INSERT INTO giga_event_attempts(event_id, attempt, started_at, finished_at, outcome)
SELECT event_id, attempt, (doc->>'claimed_at')::timestamptz, (doc->>'finished_at')::timestamptz, doc->>'outcome'
FROM import_giga_attempts
ON CONFLICT (event_id, attempt) DO UPDATE SET started_at = excluded.started_at,
    finished_at = excluded.finished_at, outcome = excluded.outcome;

-- Pending covers both unreviewed and in_review. Replay only actual v1 edges;
-- never reopen a terminal legacy candidate or manufacture a promotion target.
CREATE TEMP TABLE import_giga_reviews ON COMMIT DROP AS
SELECT r.doc->>'candidate_id' AS old_id, (r.doc->>'id')::bigint AS old_review,
       r.doc->>'previous_state' AS previous_state, r.doc->>'new_state' AS new_state,
       r.doc->>'reason' AS reason, r.doc->>'action' AS action,
       r.doc#>>'{promotion_target,kind}' AS target_kind,
       op.operator_key, m.id AS memory_id, l.id AS lesson_id
FROM legacy r
LEFT JOIN operators op ON op.operator_key = r.doc->>'operator_identity'
LEFT JOIN memories m ON r.doc#>>'{promotion_target,kind}' = 'memory'
    AND m.id::text = r.doc#>>'{promotion_target,id}' AND m.operator_key = op.operator_key
LEFT JOIN import_lessons x ON x.family = CASE r.doc#>>'{promotion_target,kind}'
    WHEN 'coding_lesson' THEN 'coding' WHEN 'project_lesson' THEN 'project' END
    AND x.old_id::text = r.doc#>>'{promotion_target,id}'
LEFT JOIN lessons l ON l.id = x.id
WHERE r.rel = 'giga_reviews';

CREATE TEMP TABLE import_giga_candidates ON COMMIT DROP AS
WITH proofs AS (
    SELECT s.doc->>'candidate_id' AS old_id, min(t.old_id) AS event_key,
           array_agg(t.source_id ORDER BY t.ordinal) FILTER (WHERE (s.doc->>'is_proof')::boolean) AS proof_ids
    FROM legacy s LEFT JOIN import_giga_sources t ON t.old_id = s.doc->>'event_id'
        AND t.source_id = s.doc->>'source_id' AND t.digest = s.doc->>'content_hash'
        AND t.role = s.doc->>'source_role' AND s.doc->>'source_type' = 'turn'
    JOIN import_giga_events x ON x.old_id = s.doc->>'event_id'
    WHERE s.rel = 'giga_candidate_sources'
    GROUP BY 1 HAVING count(*) = count(t.source_id) AND count(DISTINCT t.old_id) = 1
        AND bool_and(coalesce(s.doc->>'scope_room', x.old_room) = x.old_room)
), history AS (
    SELECT *, lag(new_state, 1, 'unreviewed') OVER (PARTITION BY old_id ORDER BY old_review) AS prior
    FROM import_giga_reviews
), valid AS (
    SELECT old_id, (array_agg(new_state ORDER BY old_review DESC))[1] AS final_state,
           bool_and(previous_state = prior AND new_state IN ('in_review','curio','promoted','dismissed')
                    AND prior NOT IN ('promoted','dismissed') AND prior <> new_state
                    AND action = CASE new_state WHEN 'promoted' THEN 'promote' WHEN 'in_review' THEN 'start_review'
                        WHEN 'curio' THEN 'curio' WHEN 'dismissed' THEN 'dismiss' END) AS continuous
    FROM history GROUP BY old_id
)
SELECT p.old_id, nextval('giga_candidates_candidate_id_seq') AS candidate_id, e.event_id,
       e.room, p.proof_ids, c.doc
FROM legacy c JOIN proofs p ON p.old_id = c.doc->>'candidate_id' AND p.event_key = c.doc->>'event_id'
JOIN giga_events e ON e.capture_key = p.event_key AND e.queue_state = 'done'
LEFT JOIN valid v ON v.old_id = p.old_id
LEFT JOIN import_giga_reviews r ON r.old_id = p.old_id AND r.new_state = 'promoted'
WHERE c.rel = 'giga_candidates' AND c.doc->>'session_id' = e.capture_session
  AND pg_temp.import_room(c.doc->>'room') = e.room
  AND coalesce(c.doc->>'scope_room', c.doc->>'room') = c.doc->>'room'
  AND c.doc->'proof_refs' @> to_jsonb(p.proof_ids) AND c.doc->'proof_refs' <@ to_jsonb(p.proof_ids)
  AND coalesce(v.continuous, true) AND coalesce(v.final_state, 'unreviewed') = c.doc->>'review_state'
  AND (r.old_id IS NULL OR (r.operator_key IS NOT NULL AND r.target_kind = c.doc->>'kind' AND (
      EXISTS (SELECT FROM memories WHERE id = r.memory_id AND room = e.room)
      OR EXISTS (SELECT FROM lessons WHERE id = r.lesson_id AND scope = e.room))))
ORDER BY p.old_id;

INSERT INTO giga_candidates(candidate_id, event_id, room, summary, proof_ids, created_at)
SELECT candidate_id, event_id, room, coalesce(nullif(doc->>'gist',''), doc->>'proposed_title'),
       proof_ids, (doc->>'created_at')::timestamptz FROM import_giga_candidates;

DO $$
DECLARE
    r record;
BEGIN
    FOR r IN SELECT c.candidate_id, h.* FROM import_giga_reviews h
             JOIN import_giga_candidates c USING (old_id) ORDER BY h.old_review LOOP
        PERFORM set_config('athanor.giga_review_note', r.reason, true);
        PERFORM set_config('athanor.giga_operator', coalesce(r.operator_key, ''), true);
        UPDATE giga_candidates SET review_state = CASE r.new_state WHEN 'in_review' THEN 'pending' ELSE r.new_state END
        WHERE candidate_id = r.candidate_id;

        IF r.new_state = 'promoted' THEN
            INSERT INTO giga_promotion_targets(review_id, memory_id, lesson_id)
            VALUES (currval('giga_reviews_review_id_seq'), r.memory_id, r.lesson_id);
        END IF;
    END LOOP;
    PERFORM set_config('athanor.giga_review_note', '', true);
    PERFORM set_config('athanor.giga_operator', '', true);
END $$;

INSERT INTO import_archive(rel, doc, reason)
SELECT rel, doc, 'GIGA event has no room' FROM legacy WHERE rel = 'giga_events' AND doc->>'room' IS NULL
UNION ALL
SELECT a.rel, a.doc, 'Prior replay or inconsistent attempt; v1 has one attempt ledger per event'
FROM legacy a WHERE a.rel = 'giga_event_attempts' AND NOT EXISTS (SELECT FROM import_giga_attempts t WHERE t.doc = a.doc)
UNION ALL
SELECT s.rel, s.doc, 'No unique, verified v1 capture for this pointer'
FROM legacy s WHERE s.rel IN ('giga_event_sources', 'giga_turn_identities') AND NOT EXISTS (
    SELECT FROM giga_turn_identities t WHERE t.capture_key = s.doc->>'event_id'
        AND t.source_id = s.doc->>'source_id' AND (s.rel = 'giga_event_sources' OR
            (t.room = pg_temp.import_room(s.doc->>'room') AND t.capture_session = s.doc->>'session_id')))
UNION ALL
SELECT c.rel, c.doc, 'Candidate lacks verified evidence, scoped destination or representable review history'
FROM legacy c WHERE c.rel IN ('giga_candidates','giga_candidate_sources','giga_reviews')
  AND NOT EXISTS (SELECT FROM import_giga_candidates t WHERE t.old_id = c.doc->>'candidate_id')
UNION ALL
SELECT rel, doc, 'Non-proof context pointer has no v1 candidate field' FROM legacy s
WHERE rel = 'giga_candidate_sources' AND NOT (doc->>'is_proof')::boolean
  AND EXISTS (SELECT FROM import_giga_candidates t WHERE t.old_id = s.doc->>'candidate_id')
UNION ALL
SELECT rel, doc, 'Legacy review step has no distinct v1 transition' FROM legacy r
WHERE rel = 'giga_reviews' AND doc->>'new_state' = 'in_review' AND doc->>'previous_state' <> 'curio'
  AND EXISTS (SELECT FROM import_giga_candidates t WHERE t.old_id = r.doc->>'candidate_id')
UNION ALL
SELECT rel, doc, 'Legacy GIGA diagnostics and replay history have no v1 relation'
FROM legacy WHERE rel IN ('giga_event_replays','giga_review_resonances','giga_window_replacements');

-- Older installations allowed opaque text keys. Preserve UUIDs, and give
-- other keys a stable, domain-separated identity for the book-to-swarm join.
CREATE FUNCTION pg_temp.worker_uuid(domain_name text, key text) RETURNS uuid
LANGUAGE SQL IMMUTABLE STRICT AS $$
    SELECT CASE WHEN key ~* '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
                THEN key::uuid ELSE substr(encode(sha256(convert_to(domain_name || ':' || key, 'UTF8')), 'hex'), 1, 32)::uuid END
$$;

INSERT INTO worker_swarms(swarm_id, room, created_at)
SELECT pg_temp.worker_uuid('swarm', doc->>'swarm_id'), pg_temp.import_room(doc->>'room'),
       (doc->>'created_at')::timestamptz FROM legacy WHERE rel = 'worker_lifecycle.swarms';

CREATE TEMP TABLE import_workers ON COMMIT DROP AS
SELECT pg_temp.worker_uuid('instance', i.doc->>'instance_id') AS instance_id,
       pg_temp.worker_uuid('swarm', b.doc->>'swarm_id') AS swarm_id,
       (i.doc->>'created_at')::timestamptz AS created_at,
       CASE WHEN i.doc->>'state' = 'retired' THEN 'retired'
            WHEN i.doc->>'settled_outcome' IS NOT NULL THEN 'settled'
            WHEN i.doc->>'state' IN ('handoff_only','wrapping') THEN 'handoff_pending'
            WHEN i.doc->>'bound_session' IS NULL THEN 'reserved' ELSE 'working' END AS phase
FROM legacy i JOIN legacy b ON i.doc->>'book_id' = b.doc->>'book_id'
WHERE i.rel = 'worker_lifecycle.instances' AND b.rel = 'worker_lifecycle.books';

INSERT INTO worker_instances(instance_id, swarm_id, created_at)
SELECT instance_id, swarm_id, created_at FROM import_workers;
UPDATE worker_instances w SET phase = 'starting' FROM import_workers i
WHERE w.instance_id = i.instance_id AND i.phase NOT IN ('reserved','retired');
UPDATE worker_instances w SET phase = 'working' WHERE w.phase = 'starting';
UPDATE worker_instances w SET phase = i.phase FROM import_workers i
WHERE w.instance_id = i.instance_id AND i.phase IN ('settled','handoff_pending','retired');

-- A legacy settlement without handoff ended work but did not retire the
-- instance. Only disposal closes the remaining phases of that swarm.
CREATE TEMP TABLE disposed_swarms ON COMMIT DROP AS
SELECT pg_temp.worker_uuid('swarm', doc->>'swarm_id') AS swarm_id
FROM legacy WHERE rel = 'worker_lifecycle.swarms' AND doc->>'disposed_at' IS NOT NULL;

UPDATE worker_instances SET phase = 'retired'
WHERE phase <> 'retired' AND swarm_id IN (SELECT swarm_id FROM disposed_swarms);
UPDATE worker_swarms SET state = 'disposed'
WHERE swarm_id IN (SELECT swarm_id FROM disposed_swarms);

INSERT INTO import_archive(rel, doc, reason)
SELECT rel, doc, 'v1 retains swarm membership and phase, not legacy notebook or admission state'
FROM legacy WHERE rel IN ('worker_lifecycle.books','worker_lifecycle.entries','worker_lifecycle.operations',
    'worker_lifecycle.instance_admissions','worker_lifecycle.retained','worker_lifecycle.dispositions','worker_lifecycle.requests');
