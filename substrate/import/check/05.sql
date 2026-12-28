DO $$
DECLARE
    rounds bigint;
BEGIN
    SELECT q.quest_id INTO STRICT rounds FROM docket_quests q JOIN docket_goals g USING (goal_id)
    WHERE g.slug = '00000000-0000-0000-0000-000000005001' AND g.status = 'archived'
      AND g.owner_room = 'study' AND g.recurrent AND q.slug = '00000000-0000-0000-0000-000000005002'
      AND q.claim_epoch = 2 AND q.state = 'settled' AND q.title = 'Beacon rounds'
      AND q.acceptance_digest = digest('{"criteria":["east","west"]}', 'sha256');

    IF (SELECT array_agg(state ORDER BY event_id) FROM docket_events WHERE quest_id = rounds)
        IS DISTINCT FROM ARRAY['draft','offered','claimed','submitted','settled'] THEN
        RAISE EXCEPTION 'settled quest did not traverse the guarded ledger';
    END IF;
    IF NOT EXISTS (SELECT FROM docket_quests q JOIN docket_goals g USING (goal_id)
        WHERE q.slug = '00000000-0000-0000-0000-000000005003' AND q.state = 'abandoned'
            AND g.owner_room IS NULL AND g.status = 'draft') THEN
        RAISE EXCEPTION 'standalone cancellation gained authority or lost its parent';
    END IF;
    IF NOT EXISTS (SELECT FROM docket_attempts a JOIN docket_progress p USING (attempt_id)
        WHERE a.quest_id = rounds AND a.claim_epoch = 1 AND a.state = 'reclaimed' AND p.body = 'At pier') THEN
        RAISE EXCEPTION 'progress detached from reclaimed epoch';
    END IF;
    IF (SELECT array_agg(i.criterion || ':' || v.verdict || ':' || v.closes_attempt::text ORDER BY i.item_id)
        FROM docket_attempts a JOIN docket_verdicts v USING (attempt_id) JOIN docket_items i USING (item_id)
        WHERE a.quest_id = rounds AND a.claim_epoch = 2 AND a.state = 'settled' AND a.room = 'garden'
          AND a.lease_digest = decode(repeat('c',64),'hex') AND a.summary = 'East lit' AND v.reviewer = 'study')
        IS DISTINCT FROM ARRAY['east:met:false','west:not_applicable:true'] THEN
        RAISE EXCEPTION 'review, criterion order, or submission lost';
    END IF;

    IF NOT EXISTS (SELECT FROM restart_intents WHERE intent_id = '00000000-0000-0000-0000-000000005010'
        AND state = 'expired' AND NOT resume AND requester_instance = 'previous-process')
       OR NOT EXISTS (SELECT FROM restart_intents WHERE intent_id = '00000000-0000-0000-0000-000000005012'
        AND state = 'relaunching' AND claim_epoch = 1 AND relaunch_attempt = 1 AND reason = 'Reload'
        AND room = 'study' AND workspace = 'desk' AND resume AND requester_session = 'current'
        AND requester_instance = 'current-process' AND deadline_at = '2025-06-06 UTC'
        AND lease_hash = decode(repeat('1',64),'hex') AND successor_proof_hash = decode(repeat('2',64),'hex')) THEN
        RAISE EXCEPTION 'restart identity, stage or launch credentials lost';
    END IF;
    IF (SELECT array_agg(state ORDER BY sequence) FROM restart_intent_events
        WHERE intent_id = '00000000-0000-0000-0000-000000005012')
        IS DISTINCT FROM ARRAY['requested','exiting','claimed','relaunching'] THEN
        RAISE EXCEPTION 'restart ledger did not capture keeper election';
    END IF;
    IF EXISTS (SELECT FROM restart_intents WHERE requester_session = 'unbound')
       OR NOT EXISTS (SELECT FROM import_archive WHERE rel = 'restart.intents' AND doc->>'requester_session' = 'unbound')
       OR EXISTS (SELECT FROM restart_capabilities)
       OR NOT EXISTS (SELECT FROM import_archive WHERE rel='docket.room_capabilities'
            AND doc->>'room'='study' AND doc->>'capability_hash'=repeat('a',64))
       OR NOT EXISTS (SELECT FROM docket_capabilities WHERE room='study')
       OR EXISTS (SELECT FROM docket_capabilities WHERE digest=decode(repeat('a',64),'hex'))
       OR NOT EXISTS (SELECT FROM import_archive WHERE rel='restart.principal_capabilities'
            AND doc->>'principal'='study' AND doc->>'capability_hash'=repeat('d',64))
       OR (SELECT count(*) FROM import_archive WHERE rel = 'restart.principal_capabilities'
           AND doc->>'capability_hash' = repeat('3',64)) <> 2 THEN
        RAISE EXCEPTION 'restart authority was invented or lost';
    END IF;
END $$;
