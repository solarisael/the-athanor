DO $$
BEGIN
    IF NOT EXISTS (
        SELECT FROM giga_events e JOIN giga_turn_identities t USING(event_id)
        JOIN giga_event_attempts a USING(event_id) JOIN giga_event_attempts b USING(event_id)
        WHERE e.capture_key = 'tide-06' AND e.room = 'study' AND e.queue_state = 'done' AND e.attempts = 2
          AND e.payload#>>'{0,text}' = 'Check the tide.' AND t.source_id = 'page-03' AND t.ordinal = 1
          AND t.capture_session = 'session-03' AND t.capture_digest = sha256(convert_to(e.payload::text, 'UTF8'))
          AND a.attempt = 1 AND a.outcome = 'retry' AND a.finished_at = '2025-01-01 01:02Z'
          AND b.attempt = 2 AND b.outcome = 'succeeded' AND b.started_at = '2025-01-01 02:00Z'
    ) THEN RAISE EXCEPTION 'GIGA turn evidence or retry history lost'; END IF;

    IF NOT EXISTS (
        SELECT FROM giga_candidates c JOIN giga_reviews r USING(candidate_id)
        JOIN giga_events e USING(event_id)
        WHERE e.capture_key = 'tide-06' AND c.proof_ids = ARRAY['page-03'] AND c.summary = 'Inspect tide marks'
          AND c.review_state = 'curio' AND r.from_state = 'pending' AND r.to_state = 'curio' AND r.note = 'keep the shell'
    ) THEN RAISE EXCEPTION 'GIGA curio audit did not follow its candidate'; END IF;

    IF NOT EXISTS (
        SELECT FROM giga_candidates c JOIN giga_reviews r USING(candidate_id)
        JOIN giga_promotion_targets p USING(review_id) JOIN lessons l ON l.id = p.lesson_id
        WHERE c.summary = 'Check before sailing' AND c.review_state = 'promoted'
          AND r.to_state = 'promoted' AND r.promotion_operator = 'reader' AND r.note = 'tide rule'
          AND l.scope = 'study' AND p.memory_id IS NULL
    ) THEN RAISE EXCEPTION 'GIGA promotion lost its scoped lesson or operator'; END IF;

    IF NOT EXISTS (SELECT FROM giga_events WHERE payload->>'event_id' = 'lost-06'
                   AND queue_state = 'dead_letter' AND attempts = 0 AND capture_key IS NULL)
       OR NOT EXISTS (SELECT FROM import_archive WHERE rel = 'giga_events' AND doc->>'event_id' = 'global-06')
       OR NOT EXISTS (SELECT FROM import_archive WHERE rel = 'giga_event_sources' AND doc->>'id' = '6002')
    THEN RAISE EXCEPTION 'Unverifiable or unscoped GIGA rows gained authority or disappeared'; END IF;

    IF NOT EXISTS (SELECT FROM worker_instances JOIN worker_swarms USING(swarm_id)
                   WHERE instance_id = '00000000-0000-4000-8000-000000006002' AND phase = 'retired'
                     AND swarm_id = '00000000-0000-4000-8000-000000006001' AND state = 'disposed')
       OR NOT EXISTS (SELECT FROM worker_instances JOIN worker_swarms USING(swarm_id)
                      WHERE instance_id = '00000000-0000-4000-8000-000000006003' AND phase = 'handoff_pending'
                        AND room = 'study' AND state = 'open' AND worker_instances.created_at = '2025-01-02Z')
    THEN RAISE EXCEPTION 'Worker book membership, phase or disposal lost'; END IF;
    IF NOT EXISTS (SELECT FROM worker_instances JOIN worker_swarms USING (swarm_id)
        WHERE instance_id = '00000000-0000-4000-8000-000000006004' AND phase = 'retired'
          AND swarm_id = '00000000-0000-4000-8000-000000006001' AND state = 'disposed')
    THEN RAISE EXCEPTION 'completed worker without handoff did not retire before disposal'; END IF;
END $$;
