DO $$
BEGIN
    IF NOT EXISTS (
        SELECT FROM active_boats b JOIN crane_outbox c USING (outbox_id)
        JOIN active_boat_paths p ON p.source_path=b.source_path AND p.memory_id=b.id
        WHERE b.id=403 AND b.room='study' AND b.operator_key='reader' AND b.body='Continue the crossing.'
          AND b.source_path='db-only/paper-boats/sha256-935fbdb871fdad52e5b51ff02e9b2b3f549dd7cb1f2172e63019dc2bec15eaec.md'
          AND c.digest='ef8de999ec977801ca1ff6366d1e76b51741056d01d383b1c77d7ce82d90a928'
          AND c.state='published' AND c.attempts=3 AND c.created_at='2026-03-01 01:00Z'
          AND c.available_at='2026-03-01 01:00:15Z'
    ) THEN RAISE EXCEPTION 'active boat identity, path reservation or published pointer lost'; END IF;

    IF NOT EXISTS (
        SELECT FROM paper_boats b JOIN crane_outbox c USING (outbox_id)
        JOIN memories m ON m.id=b.memory_id
        WHERE m.id=4004 AND m.authority_state='archived' AND c.state='dead_letter'
          AND c.record_id=m.id AND c.digest=encode(sha256(convert_to(m.body,'UTF8')),'hex')
    ) OR EXISTS (SELECT FROM active_boat_paths WHERE memory_id=4004) THEN
        RAISE EXCEPTION 'historical boat lost its receipt, retained its path or became deliverable';
    END IF;

    IF (SELECT count(*) FROM hallway_members WHERE hallway IN ('crossing','harbor') AND room IN ('study','garden'))<>4
       OR NOT EXISTS (SELECT FROM hallway_knock_admission WHERE to_room='garden' AND from_room='study')
       OR EXISTS (SELECT FROM hallway_knock_admission WHERE to_room='study' AND from_room='garden')
       OR NOT EXISTS (SELECT FROM import_archive WHERE rel='hallway_knock_policies' AND doc->>'id'='4305') THEN
        RAISE EXCEPTION 'hallway access changed or conflicting policies widened admission';
    END IF;

    IF (SELECT count(DISTINCT request_id) FROM hallway_messages WHERE sequence IN (4111,4211))<>2
       OR NOT EXISTS (SELECT FROM hallway_messages WHERE sequence=4211 AND hallway='harbor'
                      AND from_room='study' AND thread IS NULL AND body='Check the moorings.') THEN
        RAISE EXCEPTION 'per-channel cursors or repeated retry keys collapsed';
    END IF;

    IF (SELECT count(*) FROM (VALUES (4111,'completed','Raise the sail.'),
                                     (4112,'failed','Light the beacon.'),
                                     (4113,'expired','Lower the anchor.')) AS expected(id,state,body)
        JOIN hallway_messages m ON m.sequence=expected.id AND m.body=expected.body
        JOIN hallway_knocks k ON k.knock_id=('40000000-0000-4000-8000-00000000'||expected.id)::uuid
        WHERE m.hallway='crossing' AND m.thread='night-watch' AND m.from_room='study'
          AND k.from_room=m.from_room AND k.to_room='garden' AND k.prompt=m.body AND k.status=expected.state
          AND k.message_sequence=m.sequence
          AND k.created_at='2026-03-01 06:00Z' AND k.expires_at='2026-03-01 06:02Z'
          AND (k.claim_token IS NULL)=(expected.state='expired')
          AND k.claim_until IS NOT DISTINCT FROM CASE WHEN expected.state<>'expired' THEN '2026-03-01 06:00:30Z'::timestamptz END
    )<>3 THEN RAISE EXCEPTION 'knock state, prompt or claim provenance lost'; END IF;

    IF (SELECT array_agg((hallway,room,thread,sequence)::text ORDER BY sequence) FROM hallway_read_positions)
       IS DISTINCT FROM ARRAY['(crossing,garden,night-watch,4112)','(harbor,garden,"",4211)'] THEN
        RAISE EXCEPTION 'room read position changed channel, thread or message';
    END IF;
END;
$$;
