INSERT INTO docket.room_capabilities (room, operation_class, capability_hash)
VALUES ('study', 'docket_write', repeat('a',64));

INSERT INTO docket.goals (goal_id, house_id, title, intent, status, intent_authority_principal,
                          steward_room, steward_spirit, activated_at, recurrence_interval)
VALUES ('00000000-0000-0000-0000-000000005001', 'house', 'Beacon rounds', 'Keep watch',
        'retired', 'reader', 'study', 'reader', '2025-06-01 UTC', '1 day');

INSERT INTO docket.quests (quest_id, house_id, goal_id, kind, title, body, posted_by_room, posted_by_spirit,
                           state, claim_epoch, intent_authority_principal, activated_at, review_class,
                           acceptance_policy, acceptance_policy_digest)
VALUES ('00000000-0000-0000-0000-000000005002', 'house', '00000000-0000-0000-0000-000000005001',
        'inspection', 'Beacon rounds', 'Report both lights', 'study', 'reader', 'settled', 2,
        'reader', '2025-06-02 UTC', 'R1', '{"criteria":["east","west"]}',
        encode(digest('{"criteria":["east","west"]}', 'sha256'), 'hex'));

INSERT INTO docket.quests (quest_id, house_id, kind, title, body, posted_by_room, posted_by_spirit, state)
VALUES ('00000000-0000-0000-0000-000000005003', 'house', 'inspection', 'Beacon rounds',
        'Duplicate draft', 'study', 'reader', 'cancelled');

INSERT INTO docket.quest_dependencies (quest_id, depends_on_quest_id)
VALUES ('00000000-0000-0000-0000-000000005003', '00000000-0000-0000-0000-000000005002');

INSERT INTO docket.quest_acceptance_items (quest_id, position, criterion, verdict, settled_by_role,
                                           settled_by_room, settled_by_spirit, settled_at)
VALUES ('00000000-0000-0000-0000-000000005002', 2, 'west', 'not_applicable', 'reviewer', 'study', 'reader', '2025-06-04 UTC'),
       ('00000000-0000-0000-0000-000000005002', 1, 'east', 'met', 'reviewer', 'study', 'reader', '2025-06-03 UTC');

INSERT INTO docket.quest_attempts (attempt_id, quest_id, claim_epoch, quest_revision, claimant_room,
                                   claimant_spirit, session_id, lease_token_hash, lease_expires_at, idempotency_key, state)
VALUES ('00000000-0000-0000-0000-000000005004', '00000000-0000-0000-0000-000000005002',
        1, 1, 'garden', 'gardener', 'first', repeat('b',64), '2025-06-02 UTC', 'first', 'reclaimed'),
       ('00000000-0000-0000-0000-000000005005', '00000000-0000-0000-0000-000000005002',
        2, 2, 'garden', 'gardener', 'second', repeat('c',64), '2025-06-03 UTC', 'second', 'yielded');

INSERT INTO docket.quest_receipts (receipt_id, quest_id, attempt_id, kind, body, digest,
                                   submitted_by_room, submitted_by_spirit, authored_role, idempotency_key)
VALUES ('00000000-0000-0000-0000-000000005006', '00000000-0000-0000-0000-000000005002',
        '00000000-0000-0000-0000-000000005005', 'inspection', 'East lit', encode(digest('East lit','sha256'),'hex'),
        'garden', 'gardener', 'executor', 'report'),
       ('00000000-0000-0000-0000-000000005007', '00000000-0000-0000-0000-000000005002',
        '00000000-0000-0000-0000-000000005004', 'submission', 'At pier', encode(digest('At pier','sha256'),'hex'),
        'garden', 'gardener', 'executor', 'pier');
INSERT INTO docket.quest_events (quest_id, attempt_id, event_kind, principal, detail)
VALUES ('00000000-0000-0000-0000-000000005002', '00000000-0000-0000-0000-000000005005',
        'submitted', 'garden:gardener', '{"receiptId":"00000000-0000-0000-0000-000000005006"}');

INSERT INTO restart.principal_capabilities (principal, operation_class, capability_hash)
VALUES ('study', 'restart_request', repeat('d',64)), ('keeper', 'restart_claim', repeat('e',64)),
       ('study', 'restart_verify', repeat('3',64)), ('study', 'restart_exit', repeat('3',64));

INSERT INTO restart.intents (intent_id, harness, workspace, mode, reason, consent_source, requester_room,
                             requester_spirit, requester_session, idempotency_key, state, expires_at)
VALUES ('00000000-0000-0000-0000-000000005010', 'omp', 'desk', 'fresh', 'Old request', 'operator-approval',
        'study', 'reader', 'old', 'old', 'expired', '2025-01-01 UTC'),
       ('00000000-0000-0000-0000-000000005011', 'omp', 'desk', 'fresh', 'No binding', 'operator-approval',
        'study', 'reader', 'unbound', 'unbound', 'expired', '2024-01-01 UTC');

INSERT INTO restart.intents (intent_id, harness, workspace, mode, session_id, reason, consent_source, requester_room,
                             requester_spirit, requester_session, idempotency_key, state, expires_at, claim_epoch,
                             claimant, claim_idempotency_key, lease_token_hash, claimed_at, relaunch_attempts, relaunching_deadline_at)
VALUES ('00000000-0000-0000-0000-000000005012', 'omp', 'desk', 'resume', 'current', 'Reload', 'operator-approval',
        'study', 'reader', 'current', 'current', 'relaunching', '2025-06-05 UTC', 1,
        'keeper', 'claim', repeat('1',64), '2025-06-04 UTC', 1, '2025-06-06 UTC');
INSERT INTO restart.intent_instances (intent_id, requester_instance)
VALUES ('00000000-0000-0000-0000-000000005010', 'previous-process'),
       ('00000000-0000-0000-0000-000000005012', 'current-process');
INSERT INTO restart.successor_proofs (intent_id, claim_epoch, relaunch_attempt, proof_hash)
VALUES ('00000000-0000-0000-0000-000000005012', 1, 1, repeat('2',64));
INSERT INTO restart.intent_events (intent_id, claim_epoch, event_kind, principal)
VALUES ('00000000-0000-0000-0000-000000005012', 1, 'claimed', 'keeper');
