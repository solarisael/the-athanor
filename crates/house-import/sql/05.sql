-- UUID slugs keep the source identity; attempts are keyed by quest and epoch.
-- The organ triggers write the v1 transition ledgers, not the legacy event payloads.
INSERT INTO import_archive (rel, doc, reason)
SELECT rel, doc, CASE rel
    WHEN 'docket.quest_dependencies' THEN 'v1 has no dependency graph'
    ELSE 'legacy event payload; v1 records transitions during import'
END
FROM legacy WHERE rel IN ('docket.quest_dependencies', 'docket.quest_events', 'restart.intent_events');

-- Historical ownership and verdicts require room FKs. No legacy token may
-- authorize work: the Host provisions fresh digests when it opens each room.
INSERT INTO docket_capabilities (room, digest)
SELECT pg_temp.import_room(doc->>'room'), gen_random_bytes(32)
FROM legacy WHERE rel = 'docket.room_capabilities';

INSERT INTO import_archive (rel, doc, reason)
SELECT rel, doc, 'legacy grant belongs to a different House key; provision at startup'
FROM legacy WHERE rel IN ('docket.room_capabilities', 'restart.principal_capabilities');

INSERT INTO docket_goals (slug, title, status, owner_room, recurrent, created_at)
SELECT doc->>'goal_id', doc->>'title',
       CASE WHEN doc->>'status' IN ('draft', 'offered') THEN 'draft' ELSE 'active' END,
       c.room, doc->>'recurrence_interval' IS NOT NULL, (doc->>'created_at')::timestamptz
FROM legacy LEFT JOIN docket_capabilities c
    ON c.room = pg_temp.import_room(doc->>'steward_room')
WHERE rel = 'docket.goals' ORDER BY doc->>'goal_id';

UPDATE docket_goals g SET status = 'archived'
FROM legacy WHERE rel = 'docket.goals' AND g.slug = doc->>'goal_id'
    AND doc->>'status' IN ('retired', 'cancelled', 'blocked');

-- A standalone post needs a distinct parent in v1, but confers no goal ownership.
INSERT INTO docket_goals (slug, title, status, created_at)
SELECT 'standalone-' || (doc->>'quest_id'), doc->>'title',
       CASE WHEN doc->>'activated_at' IS NULL THEN 'draft' ELSE 'active' END,
       (doc->>'created_at')::timestamptz
FROM legacy WHERE rel = 'docket.quests' AND doc->>'goal_id' IS NULL ORDER BY doc->>'quest_id';

INSERT INTO docket_quests (goal_id, slug, title, claim_epoch, created_at)
SELECT g.goal_id, doc->>'quest_id', doc->>'title', (doc->>'claim_epoch')::bigint,
       (doc->>'created_at')::timestamptz
FROM legacy JOIN docket_goals g ON g.slug = coalesce(doc->>'goal_id', 'standalone-' || (doc->>'quest_id'))
WHERE rel = 'docket.quests' ORDER BY doc->>'quest_id';

CREATE TEMP TABLE import_quests ON COMMIT DROP AS
SELECT q.quest_id, doc, doc->>'state' AS state,
       doc->>'parent_quest_id' AS parent, decode(doc->>'acceptance_policy_digest', 'hex') AS seal
FROM legacy JOIN docket_quests q ON q.slug = doc->>'quest_id' WHERE rel = 'docket.quests';

-- Only a single successor fits v1's recurrence link. Branches stay in the source snapshot.
UPDATE docket_quests q SET predecessor_id = p.quest_id
FROM (SELECT *, count(*) OVER (PARTITION BY parent) AS siblings FROM import_quests) child
JOIN docket_quests p ON p.slug = child.parent
WHERE q.quest_id = child.quest_id AND child.siblings = 1 AND p.goal_id = q.goal_id;

CREATE TEMP TABLE import_items ON COMMIT DROP AS
SELECT nextval('docket_items_item_id_seq') AS item_id, q.quest_id, l.doc
FROM legacy l JOIN docket_quests q ON q.slug = l.doc->>'quest_id'
WHERE l.rel = 'docket.quest_acceptance_items' ORDER BY q.quest_id, (l.doc->>'position')::integer;

INSERT INTO docket_items (item_id, quest_id, criterion)
SELECT item_id, quest_id, doc->>'criterion' FROM import_items;

-- Never reseal an inconsistent policy, reopen a quarantine, or activate a cancelled draft.
UPDATE docket_quests q SET state = 'abandoned', abandon_reason = 'legacy ' || s.state
FROM import_quests s WHERE q.quest_id = s.quest_id AND s.state IN ('blocked', 'quarantined', 'cancelled');

UPDATE docket_quests q SET state = 'offered', acceptance_digest = s.seal
FROM import_quests s WHERE q.quest_id = s.quest_id AND q.state = 'draft' AND s.state <> 'draft'
    AND s.seal = docket_policy_digest(q.quest_id);

INSERT INTO import_archive (rel, doc, reason)
SELECT 'docket.quests', s.doc, 'unverifiable acceptance policy; retained as draft'
FROM import_quests s JOIN docket_quests q USING (quest_id) WHERE q.state = 'draft' AND s.state <> 'draft';

UPDATE docket_quests q SET state = 'claimed'
FROM import_quests s WHERE q.quest_id = s.quest_id AND q.state = 'offered'
    AND s.state IN ('claimed', 'submitted', 'refused', 'settled');
UPDATE docket_quests q SET state = 'submitted'
FROM import_quests s WHERE q.quest_id = s.quest_id AND q.state = 'claimed'
    AND s.state IN ('submitted', 'refused', 'settled');

-- Legacy receipt kinds were caller-defined. The event binds the actual submission.
CREATE TEMP TABLE import_receipts ON COMMIT DROP AS
SELECT r.doc, r.doc->>'attempt_id' AS attempt, r.doc->>'quest_id' AS quest,
       EXISTS (
           SELECT FROM legacy e WHERE e.rel = 'docket.quest_events' AND e.doc->>'event_kind' = 'submitted'
             AND e.doc->>'quest_id' = r.doc->>'quest_id' AND e.doc->>'attempt_id' = r.doc->>'attempt_id'
             AND e.doc->'detail'->>'receiptId' = r.doc->>'receipt_id'
       ) AS submitted
FROM legacy r WHERE r.rel = 'docket.quest_receipts';

-- Close each superseded epoch before the next insert: only one active attempt may exist.
-- A legacy submit yielded its lease; v1 keeps the submission active until review.
DO $$
DECLARE
    a record;
    id bigint;
BEGIN
    FOR a IN
        SELECT q.quest_id, q.state AS quest_state, l.doc, l.doc->>'state' AS state,
               (l.doc->>'claim_epoch')::bigint AS epoch, q.claim_epoch AS current_epoch,
               r.doc->>'body' AS summary, r.doc->>'idempotency_key' AS submit_key
        FROM legacy l JOIN docket_quests q ON q.slug = l.doc->>'quest_id'
        LEFT JOIN import_receipts r ON r.quest = q.slug AND r.attempt = l.doc->>'attempt_id' AND r.submitted
        WHERE l.rel = 'docket.quest_attempts' ORDER BY q.quest_id, epoch
    LOOP
        INSERT INTO docket_attempts (quest_id, room, claim_epoch, session_id, retry_key, created_at,
                                     lease_digest, lease_until, summary, submit_key)
        VALUES (a.quest_id, pg_temp.import_room(a.doc->>'claimant_room'), a.epoch, a.doc->>'session_id',
                a.doc->>'idempotency_key', (a.doc->>'started_at')::timestamptz,
                decode(a.doc->>'lease_token_hash', 'hex'), (a.doc->>'lease_expires_at')::timestamptz,
                a.summary, a.submit_key) RETURNING attempt_id INTO id;

        IF a.epoch = a.current_epoch AND (a.quest_state = 'submitted'
            OR (a.quest_state = 'claimed' AND a.state = 'active')) THEN
            CONTINUE;
        END IF;

        UPDATE docket_attempts SET state = CASE
            WHEN a.state = 'finished' THEN 'settled'
            WHEN a.state IN ('reclaimed', 'active') THEN 'reclaimed'
            ELSE 'yielded' END
        WHERE attempt_id = id;
    END LOOP;
END $$;

INSERT INTO docket_progress (attempt_id, body, created_at, retry_key)
SELECT a.attempt_id, r.doc->>'body', (r.doc->>'created_at')::timestamptz, r.doc->>'idempotency_key'
FROM import_receipts r JOIN legacy l ON l.rel = 'docket.quest_attempts'
    AND l.doc->>'attempt_id' = r.attempt AND l.doc->>'quest_id' = r.quest
JOIN docket_quests q ON q.slug = r.quest
JOIN docket_attempts a ON a.quest_id = q.quest_id AND a.claim_epoch = (l.doc->>'claim_epoch')::bigint
WHERE NOT r.submitted ORDER BY r.doc->>'created_at', r.doc->>'receipt_id';

INSERT INTO import_archive (rel, doc, reason)
SELECT 'docket.quest_receipts', r.doc, 'receipt has no matching attempt in its quest'
FROM import_receipts r WHERE NOT EXISTS (
    SELECT FROM legacy l WHERE l.rel = 'docket.quest_attempts' AND l.doc->>'attempt_id' = r.attempt
        AND l.doc->>'quest_id' = r.quest
);

-- Only independent, still-authorized reviewers may enter the v1 verdict ledger.
WITH reviews AS (
    SELECT a.attempt_id, i.item_id, c.room, i.doc->>'verdict' AS verdict, s.state,
           row_number() OVER (PARTITION BY a.attempt_id ORDER BY (i.doc->>'settled_at')::timestamptz DESC, i.item_id DESC) AS last_review
    FROM import_items i JOIN import_quests s USING (quest_id)
    JOIN docket_quests q USING (quest_id) JOIN docket_attempts a ON a.quest_id = q.quest_id AND a.claim_epoch = q.claim_epoch
    JOIN docket_capabilities c ON c.room = pg_temp.import_room(i.doc->>'settled_by_room')
    JOIN spirits p ON p.room = c.room AND p.status = 'active'
    WHERE q.state = 'submitted' AND a.state = 'active' AND a.summary IS NOT NULL AND a.room <> c.room
        AND i.doc->>'verdict' IN ('met', 'not_applicable', 'not_met', 'refused')
)
INSERT INTO docket_verdicts (attempt_id, item_id, reviewer, verdict, closes_attempt)
SELECT attempt_id, item_id, room, CASE WHEN verdict IN ('not_met', 'refused') THEN 'rejected' ELSE verdict END,
       state IN ('settled', 'refused') AND last_review = 1 FROM reviews;

INSERT INTO import_archive (rel, doc, reason)
SELECT 'docket.quest_acceptance_items', i.doc, 'criterion retained; verdict lacks an eligible v1 review binding'
FROM import_items i WHERE i.doc->>'verdict' <> 'pending'
    AND NOT EXISTS (SELECT FROM docket_verdicts v WHERE v.item_id = i.item_id);

UPDATE docket_attempts a SET state = 'settled'
FROM import_quests s WHERE a.quest_id = s.quest_id AND a.state = 'active' AND s.state IN ('settled', 'refused');
UPDATE docket_quests q SET state = s.state
FROM import_quests s WHERE q.quest_id = s.quest_id AND q.state = 'submitted' AND s.state IN ('settled', 'refused');

-- Legacy never persisted a verified successor process. Neither a session nor a
-- spirit is a substitute. A retry also overwrote the first launch proof.
CREATE TEMP TABLE import_restarts ON COMMIT DROP AS
SELECT i.doc, n.doc->>'requester_instance' AS instance, p.doc->>'proof_hash' AS proof,
       CASE
           WHEN n.doc IS NULL THEN 'restart has no requester instance'
           WHEN i.doc->>'state' = 'verified' THEN 'legacy verification has no successor instance'
           WHEN (i.doc->>'claim_epoch')::bigint > 1 THEN 'v1 permits one keeper election'
           WHEN (i.doc->>'relaunch_attempts')::integer > 1 THEN 'prior launch proof was not retained'
           WHEN (i.doc->>'relaunch_attempts')::integer = 1 AND
                (p.doc IS NULL OR p.doc->>'proof_hash' = i.doc->>'lease_token_hash') THEN 'missing or conflicting launch proof'
           WHEN (i.doc->>'state' IN ('claimed', 'relaunching') OR (i.doc->>'relaunch_attempts')::integer > 0)
                AND i.doc->>'claim_epoch' = '0' THEN 'missing keeper election'
           WHEN i.doc->>'state' = 'relaunching' AND i.doc->>'relaunch_attempts' = '0' THEN 'missing launch attempt'
           WHEN i.doc->>'state' IN ('requested', 'exiting') AND i.doc->>'claim_epoch' <> '0' THEN 'claim precedes keeper election'
           WHEN i.doc->>'state' = 'claimed' AND i.doc->>'relaunch_attempts' <> '0' THEN 'launch precedes relaunching state'
       END AS refusal
FROM legacy i LEFT JOIN legacy n ON n.rel = 'restart.intent_instances' AND n.doc->>'intent_id' = i.doc->>'intent_id'
LEFT JOIN legacy p ON p.rel = 'restart.successor_proofs' AND p.doc->>'intent_id' = i.doc->>'intent_id'
    AND p.doc->>'claim_epoch' = i.doc->>'claim_epoch' AND p.doc->>'relaunch_attempt' = i.doc->>'relaunch_attempts'
WHERE i.rel = 'restart.intents';

INSERT INTO import_archive (rel, doc, reason)
SELECT 'restart.intents', doc, refusal FROM import_restarts WHERE refusal IS NOT NULL;

-- A terminal row temporarily occupies its workspace while its history is replayed.
DO $$
DECLARE
    r record;
BEGIN
    FOR r IN
        SELECT doc, instance, proof, (doc->>'intent_id')::uuid AS id, doc->>'state' AS state
        FROM import_restarts WHERE refusal IS NULL
        ORDER BY (doc->>'state' IN ('failed', 'expired')) DESC, doc->>'created_at', id
    LOOP
        INSERT INTO restart_intents (intent_id, room, reason, created_at, updated_at, workspace,
                                     requester_session, requester_instance, resume, deadline_at)
        VALUES (r.id, pg_temp.import_room(r.doc->>'requester_room'), r.doc->>'reason',
                (r.doc->>'created_at')::timestamptz, (r.doc->>'updated_at')::timestamptz,
                r.doc->>'workspace', r.doc->>'requester_session', r.instance, r.doc->>'mode' = 'resume',
                coalesce(r.doc->>'relaunching_deadline_at', r.doc->>'exiting_deadline_at', r.doc->>'expires_at')::timestamptz);

        IF r.state IN ('exiting', 'claimed', 'relaunching') OR r.doc->>'claim_epoch' = '1'
            OR r.doc->>'failed_stage' = 'exiting' THEN
            UPDATE restart_intents SET state = 'exiting' WHERE intent_id = r.id;
        END IF;
        IF r.doc->>'claim_epoch' = '1' THEN
            UPDATE restart_intents SET state = 'claimed', claim_epoch = 1,
                lease_hash = decode(r.doc->>'lease_token_hash', 'hex') WHERE intent_id = r.id;
        END IF;
        IF r.doc->>'relaunch_attempts' = '1' THEN
            UPDATE restart_intents SET state = 'relaunching', relaunch_attempt = 1,
                successor_proof_hash = decode(r.proof, 'hex') WHERE intent_id = r.id;
        END IF;
        IF r.state IN ('failed', 'expired') THEN
            UPDATE restart_intents SET state = r.state, lease_hash = NULL, successor_proof_hash = NULL
            WHERE intent_id = r.id;
        END IF;
    END LOOP;
END $$;
