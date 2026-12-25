INSERT INTO giga_events(event_schema_version, event_id, event_type, room, session_id, created_at,
                        queue_state, attempt_count, candidate_count, last_error)
VALUES (1, 'tide-06', 'conversation_window', 'study', 'session-03', '2025-01-01Z', 'succeeded', 2, 2, NULL),
       (1, 'lost-06', 'conversation_window', 'study', 'session-03', '2025-01-02Z', 'failed', 0, 0, 'MissingText'),
       (1, 'global-06', 'task_started', NULL, 'session-03', '2025-01-03Z', 'pending', 0, 0, NULL);

INSERT INTO giga_event_sources(id, event_id, source_type, source_id, source_role, source_ordinal,
                               scope_room, scope_visibility, publication_review_required, content_hash)
VALUES (6001, 'tide-06', 'turn', 'page-03', 'user', 0, 'study', 'private', true,
        encode(sha256(convert_to('Check the tide.', 'UTF8')), 'hex')),
       (6002, 'lost-06', 'turn', 'page-03', 'user', 0, 'study', 'private', true, repeat('f', 64));

INSERT INTO giga_turn_identities(room, session_id, source_id, source_role, content_hash, event_id, origin)
SELECT scope_room, 'session-03', source_id, source_role, content_hash, event_id, 'capture'
FROM giga_event_sources WHERE id = 6001;

INSERT INTO giga_event_attempts(event_id, attempt_count, room, worker_id, claimed_at, lease_expires_at,
                                outcome, finished_at, error_class, candidate_count)
VALUES ('tide-06', 1, 'study', 'worker-06', '2025-01-01 01:00Z', '2025-01-01 01:05Z',
        'retry', '2025-01-01 01:02Z', 'Timeout', 0),
       ('tide-06', 2, 'study', 'worker-06', '2025-01-01 02:00Z', '2025-01-01 02:05Z',
        'succeeded', '2025-01-01 02:02Z', NULL, 2);

INSERT INTO giga_candidates(candidate_schema_version, candidate_id, event_id, room, session_id, kind,
    priority, novelty, durability, confidence, gist, proof_refs, scope_room, scope_visibility,
    publication_review_required, review_state, classifier_model, classifier_provider_type,
    classifier_model_version, classifier_prompt_version, classifier_configuration_digest,
    classifier_run_id, classifier_completed_at, created_at)
SELECT 1, candidate, 'tide-06', 'study', 'session-03', kind, 0.7, 0.4, 0.6, 0.8, gist, '["page-03"]',
       'study', 'private', true, state, 'agents-a1', 'ollama', '1', 'v1', repeat('a', 64), 'run-06',
       '2025-01-01 02:02Z', '2025-01-01 02:02Z'
FROM (VALUES ('shell-06','memory','Inspect tide marks','curio'),
             ('tide-rule-06','coding_lesson','Check before sailing','promoted')) AS c(candidate,kind,gist,state);

INSERT INTO giga_candidate_sources(candidate_id, event_id, source_type, source_id, source_role,
    content_hash, scope_room, scope_visibility, publication_review_required, is_proof)
SELECT c.candidate_id, s.event_id, s.source_type, s.source_id, s.source_role, s.content_hash,
       s.scope_room, s.scope_visibility, s.publication_review_required, true
FROM giga_candidates c JOIN giga_event_sources s USING (event_id) WHERE s.id = 6001;

INSERT INTO giga_reviews(id, candidate_id, action, reviewer_principal, authorization_basis,
    previous_state, new_state, reason, operator_identity, promotion_target, committed_at)
VALUES (6001,'shell-06','curio','reader','operator','unreviewed','curio','keep the shell',NULL,NULL,NULL),
       (6002,'tide-rule-06','start_review','reader','operator','unreviewed','in_review','inspect',NULL,NULL,NULL),
       (6003,'tide-rule-06','promote','reader','operator','in_review','promoted','tide rule','reader',
        '{"kind":"coding_lesson","id":3001}', '2025-01-02 12:00Z');

INSERT INTO worker_lifecycle.swarms(swarm_id, house_id, room, owner_spirit, owner_session, swarm_key, created_at, disposed_at)
VALUES ('00000000-0000-4000-8000-000000006001','house','study','study','session-03','closed','2025-01-01Z','2025-01-02Z'),
       ('active-06','house','study','study','session-03','active','2025-01-02Z',NULL);
INSERT INTO worker_lifecycle.books(book_id, swarm_id, slot_key, agent_name, task_excerpt, next_sequence, accepted_count, created_at)
VALUES ('book-06','00000000-0000-4000-8000-000000006001','a','scribe','Find the tide',2,0,'2025-01-01Z'),
       ('book-07','active-06','a','scout','Read the chart',2,0,'2025-01-02Z');
INSERT INTO worker_lifecycle.books(book_id,swarm_id,slot_key,agent_name,task_excerpt,next_sequence,accepted_count,created_at)
VALUES ('book-08','00000000-0000-4000-8000-000000006001','b','reader','Read the tide',1,0,'2025-01-01Z');
INSERT INTO worker_lifecycle.instances(instance_id,book_id,ordinal,reservation_key,token_hash,agent_name,bound_session,state,
    settled_outcome,handoff,warned,handoff_requests,own_entries,opened_count,created_at,updated_at)
VALUES ('00000000-0000-4000-8000-000000006004','book-08',1,'c',repeat('c',64),'reader','session-08','working',
    'completed',NULL,false,0,0,0,'2025-01-01Z','2025-01-02Z');

INSERT INTO worker_lifecycle.instances(instance_id, book_id, ordinal, reservation_key, token_hash, agent_name,
    bound_session, state, warned, handoff_requests, handoff, own_entries, opened_count, created_at, updated_at)
VALUES ('00000000-0000-4000-8000-000000006002','book-06',1,'a',repeat('a',64),'scribe','session-06',
        'retired',true,1,'{"result":"high tide"}',1,1,'2025-01-01Z','2025-01-02Z'),
       ('00000000-0000-4000-8000-000000006003','book-07',1,'b',repeat('b',64),'scout','session-07',
        'handoff_only',true,1,NULL,1,1,'2025-01-02Z','2025-01-03Z');
