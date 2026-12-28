DO $$
BEGIN
    IF NOT EXISTS (SELECT FROM akasha_recallable('study', 'reader') WHERE id = 401
                   AND operator_key = 'reader' AND scope = 'private' AND title = 'lighthouse'
                   AND body = 'The lighthouse flashes twice.' AND event_date = DATE '2025-04-02'
                   AND created_at = '2025-04-03 12:00Z')
       OR EXISTS (SELECT FROM akasha_recallable('study', 'reader') WHERE id IN (402, 403, 404, 405)) THEN
        RAISE EXCEPTION 'import changed memory content or exposed terminal memories or a paper boat';
    END IF;

    IF NOT EXISTS (SELECT FROM memories WHERE id = 402 AND authority_state = 'superseded'
                   AND superseded_by = 401 AND title = '' AND operator_key IS NULL AND event_date IS NULL)
       OR NOT EXISTS (SELECT FROM memories WHERE id = 405 AND superseded_by = 402)
       OR NOT EXISTS (SELECT FROM memories WHERE id = 403 AND kind = 'paper-boat' AND body = 'Continue the crossing.')
       OR NOT EXISTS (SELECT FROM memories WHERE id = 404 AND scope = 'up' AND min_elevation = 0
                      AND authority_state = 'archived' AND archived_at = '2025-04-07 10:00Z') THEN
        RAISE EXCEPTION 'legacy memory chain, nulls, archive or boat missing';
    END IF;

    IF NOT EXISTS (SELECT FROM memory_amendments WHERE memory_id = 401 AND changed = 'Five seconds between flashes.'
                   AND created_at = '2025-04-05 12:01Z') THEN
        RAISE EXCEPTION 'amendment missing from corrected memory';
    END IF;

    IF EXISTS (SELECT FROM memory_amendments WHERE memory_id = 407)
       OR NOT EXISTS (SELECT FROM import_archive WHERE rel = 'memory_amendments'
                      AND doc->>'older_id' = '407' AND doc->>'newer_id' = '406') THEN
        RAISE EXCEPTION 'private amendment published to public readers or not archived';
    END IF;

    IF NOT EXISTS (SELECT FROM akasha_embeddings WHERE memory_id = 401 AND model = 'hf.co/zenmagnets/Nemotron-3-Embed-1B-Q4_K_M-GGUF:latest'
                   AND embedding = ARRAY[-0.5, 0.25]::real[] || array_fill(0::real, ARRAY[2046]))
       OR EXISTS (SELECT FROM akasha_embeddings WHERE memory_id = 402)
       OR (SELECT count(*) FROM import_archive WHERE rel = 'memory_chunks' AND doc->>'id' IN ('2101','2103')) <> 2 THEN
        RAISE EXCEPTION 'passage vector changed or extra/null passage disposition missing';
    END IF;

    IF NOT EXISTS (SELECT FROM named_entities WHERE id = 2201 AND owner = 'study' AND subject = 'reader'
                   AND term_key = 'Beacon' AND entity_type = 'place' AND summary = 'On the north shore'
                   AND scope = 'up' AND min_elevation = 3 AND authority_state = 'active')
       OR NOT EXISTS (SELECT FROM named_entities WHERE id = 2202 AND term_key = 'Beacon' AND superseded_by = 2201)
       OR NOT EXISTS (SELECT FROM named_entities WHERE id = 2203 AND owner = 'house' AND subject IS NULL
                      AND authority_state = 'archived' AND archived_at = '2025-03-01 10:00Z')
       OR (SELECT count(*) FROM named_entities WHERE id IN (2204,2205) AND lower(term_key) = 'quay'
           AND authority_state = 'archived') <> 2 THEN
        RAISE EXCEPTION 'canon identity, scope or authority changed';
    END IF;

    -- 'study' reads its own rows and the commons, never the garden or a private commons row.
    IF (SELECT array_agg(id ORDER BY id) FROM akasha_recallable('study', 'reader'))
           IS DISTINCT FROM ARRAY[401, 406, 407, 408]::bigint[]
       OR EXISTS (SELECT FROM akasha_recallable('garden', 'former'))
       OR EXISTS (SELECT FROM memories m JOIN akasha_commons_rooms c USING (room)
                  JOIN akasha_recallable(c.room, 'reader') r ON true)
       OR EXISTS (SELECT FROM akasha_commons_rooms WHERE writable)
       OR (SELECT array_agg(c.room || ':' || s.status) FROM akasha_commons_rooms c JOIN spirits s USING (room))
           IS DISTINCT FROM (SELECT ARRAY[room || ':retired'] FROM memories WHERE id = 408) THEN
        RAISE EXCEPTION 'House commons missing, too wide or open to its own room';
    END IF;

    IF EXISTS (SELECT FROM memories m FULL JOIN akasha_memory_search s ON s.memory_id = m.id
               WHERE m.id IS NULL OR s.memory_id IS NULL
                  OR s.title_tokens IS DISTINCT FROM akasha_tokens(m.title)
                  OR s.body_tokens IS DISTINCT FROM akasha_tokens(m.body)) THEN
        RAISE EXCEPTION 'imported memories are missing from the search index';
    END IF;

    IF NOT EXISTS (SELECT FROM design_documents d JOIN spirits s USING (room)
                   WHERE d.id = 2301 AND d.authority_state = 'active' AND s.status = 'retired'
                     AND title = 'Lantern glow' AND body_json @> '{"system":"coast","doc_type":"token",
                       "body":"Double flash","values":{"strength":2},"provenance":{"source":"chart"},"tags":["light"]}')
       OR NOT EXISTS (SELECT FROM design_documents WHERE id = 2302 AND superseded_by = 2301
                      AND body_json->>'body' = 'Single flash') THEN
        RAISE EXCEPTION 'design document ownership, revision or structured content missing';
    END IF;
END;
$$;
