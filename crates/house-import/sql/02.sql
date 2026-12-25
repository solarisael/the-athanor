-- The legacy up policy has no floor beyond the strict reader/writer rank
-- comparison, already enforced by akasha_subordinates. Keep unknown writers NULL.
INSERT INTO memories (id, room, operator_key, scope, min_elevation, kind, title, body, event_date, created_at)
SELECT (doc->>'id')::bigint, pg_temp.import_room(doc->>'room'), doc->>'operator', doc->>'scope',
       CASE WHEN doc->>'scope' = 'up' THEN 0 END, doc->>'type', coalesce(doc->>'title', ''),
       doc->>'body', (doc->>'date')::date, (doc->>'created_at')::timestamptz
FROM legacy WHERE rel = 'memories';

-- Every active room reads the House's shared memories through this registration.
-- A 'house' that only scopes lessons or spells has no room to register.
INSERT INTO akasha_commons_rooms (room)
SELECT room FROM import_rooms WHERE source_room = 'house' AND room IS NOT NULL;

-- Legacy readers needed access to both ends. A v1 annotation inherits only
-- the corrected record's visibility; don't expose a narrower correction.
WITH edges AS (
    SELECT doc, older.id AS older_id, newer.id AS newer_id,
           older.room = newer.room AND (
               newer.operator_key IS NULL OR newer.scope = 'company'
               OR (older.operator_key IS NOT NULL AND older.operator_key = newer.operator_key
                   AND (older.scope = 'private' OR older.scope = newer.scope))
           ) AS safe
    FROM legacy
    JOIN memories older ON older.id = (doc->>'older_id')::bigint
    JOIN memories newer ON newer.id = (doc->>'newer_id')::bigint
    WHERE rel = 'memory_amendments'
), annotations AS (
    INSERT INTO memory_amendments (memory_id, changed, created_at)
    SELECT older_id, doc->>'changed', (doc->>'created_at')::timestamptz
    FROM edges WHERE safe
    ORDER BY (doc->>'created_at')::timestamptz, older_id, newer_id
)
INSERT INTO import_archive (rel, doc, reason)
SELECT 'memory_amendments', doc, 'v1 annotation cannot enforce the newer memory visibility'
FROM edges WHERE NOT safe;

-- v1 has one vector slot per memory. Preserve the first embedded passage
-- exactly, not an average. The old table recorded no model identifier. The
-- operator names it, or the default label keeps the vectors out of every model's search.
WITH chunks AS (
    SELECT doc, (doc->>'memory_id')::bigint AS memory_id,
           row_number() OVER (PARTITION BY doc->>'memory_id'
                              ORDER BY (doc->>'chunk_index')::integer) AS position
    FROM legacy WHERE rel = 'memory_chunks' AND doc->>'body_embedding' IS NOT NULL
), embedded AS (
    INSERT INTO akasha_embeddings (memory_id, model, embedding)
    SELECT memory_id, current_setting('athanor.import_embedding_model'), translate(doc->>'body_embedding', '[]', '{}')::real[]
    FROM chunks WHERE position = 1
)
INSERT INTO import_archive (rel, doc, reason)
SELECT 'memory_chunks', doc, 'v1 stores one vector per memory; additional embedded passage'
FROM chunks WHERE position > 1;

INSERT INTO import_archive (rel, doc, reason)
SELECT rel, doc, 'legacy passage without an embedding; v1 reads the memory body'
FROM legacy WHERE rel = 'memory_chunks' AND doc->>'body_embedding' IS NULL;

-- Stage terminal names privately until their transition releases the active
-- index. Case-only active collisions cannot be resolved by choosing a winner.
CREATE TEMP TABLE import_canon ON COMMIT DROP AS
SELECT doc, (doc->>'id')::bigint AS id,
       doc->>'authority' = 'active' AND count(*) FILTER (WHERE doc->>'authority' = 'active') OVER (
           PARTITION BY doc->>'room', doc->>'subject', lower(doc->>'name')
       ) > 1 AS ambiguous
FROM legacy WHERE rel = 'named_entities';

INSERT INTO import_archive (rel, doc, reason)
SELECT 'named_entities', doc, 'ambiguous active name under v1 case folding; retained as archived'
FROM import_canon WHERE ambiguous;

INSERT INTO named_entities (id, owner, subject, scope, min_elevation, term_key, entity_type, summary, created_at)
SELECT id, pg_temp.import_scope(doc->>'room'), doc->>'subject', doc->>'scope', (doc->>'min_elevation')::smallint,
       CASE WHEN doc->>'authority' = 'active' AND NOT ambiguous THEN doc->>'name'
            ELSE gen_random_uuid()::text END,
       doc->>'kind', doc->>'summary', (doc->>'created_at')::timestamptz
FROM import_canon;

-- The legacy catalogue was global. The identity includes system and type,
-- so neither a bare name nor its normalized spelling is a unique slug.
INSERT INTO design_documents (id, room, slug, title, body_json, created_at)
SELECT (doc->>'id')::bigint, pg_temp.import_room('house'), 'legacy-' || (doc->>'id'),
       doc->>'name', doc - 'search_tsv', (doc->>'created_at')::timestamptz
FROM legacy WHERE rel = 'design_documents';

-- v1 has mutually exclusive terminal states. An explicit archive wins;
-- retain the displaced successor link without reviving the archived row.
INSERT INTO import_archive (rel, doc, reason)
SELECT rel, doc, 'archived row also had a successor; v1 retains archive authority'
FROM legacy WHERE rel IN ('memories', 'named_entities') AND doc->>'superseded_by' IS NOT NULL
  AND (doc->>'archived_at' IS NOT NULL OR doc->>'authority' = 'archived');

CREATE TEMP TABLE pending_authority ON COMMIT DROP AS
SELECT rel, (doc->>'id')::bigint AS id, (doc->>'superseded_by')::bigint AS successor,
       (doc->>'archived_at')::timestamptz AS archived_at, NULL::text AS term_key,
       rel = 'memories' AND doc->>'type' = 'paper-boat' AS boat
FROM legacy WHERE rel IN ('memories', 'design_documents')
  AND (doc->>'superseded_by' IS NOT NULL OR doc->>'archived_at' IS NOT NULL)
UNION ALL
-- Canon had no archival timestamp; its final recorded modification is the
-- only historical time available for the terminal state.
SELECT 'named_entities', id, (doc->>'superseded_by')::bigint,
       CASE WHEN doc->>'authority' = 'archived' OR ambiguous THEN (doc->>'updated_at')::timestamptz END,
       doc->>'name', false
FROM import_canon WHERE doc->>'authority' <> 'active' OR ambiguous;

UPDATE pending_authority SET successor = NULL WHERE archived_at IS NOT NULL AND successor IS NOT NULL;

-- Retire predecessors before their successors, including many-to-one chains.
-- Map 04 finishes the deferred branch after reserve_boat_path has seen the
-- active memory. Its terminal transition releases the path, not the receipt.
CREATE FUNCTION pg_temp.finish_memories(boats_ready boolean DEFAULT true) RETURNS void
LANGUAGE plpgsql AS $$
DECLARE
    edge record;
    state text;
BEGIN
    LOOP
        FOR edge IN
            DELETE FROM pending_authority p
            WHERE (boats_ready OR NOT p.boat) AND NOT EXISTS (
                SELECT FROM pending_authority prior WHERE prior.rel = p.rel AND prior.successor = p.id
            ) RETURNING p.*
        LOOP
            state := CASE WHEN edge.successor IS NULL THEN 'archived' ELSE 'superseded' END;
            CASE edge.rel
                WHEN 'memories' THEN
                    UPDATE memories SET authority_state = state, superseded_by = edge.successor,
                        archived_at = edge.archived_at WHERE id = edge.id;
                WHEN 'named_entities' THEN
                    UPDATE named_entities SET authority_state = state, superseded_by = edge.successor,
                        archived_at = edge.archived_at, term_key = edge.term_key WHERE id = edge.id;
                WHEN 'design_documents' THEN
                    UPDATE design_documents SET authority_state = state, superseded_by = edge.successor
                    WHERE id = edge.id;
            END CASE;
        END LOOP;
        EXIT WHEN NOT FOUND;
    END LOOP;

    IF boats_ready AND EXISTS (SELECT FROM pending_authority) THEN
        RAISE EXCEPTION 'cyclic legacy supersession cannot be imported';
    END IF;
END;
$$;
SELECT pg_temp.finish_memories(false);
