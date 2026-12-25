CREATE TABLE IF NOT EXISTS akasha_embeddings (
 memory_id bigint PRIMARY KEY REFERENCES memories(id) ON DELETE CASCADE,
 model text NOT NULL CHECK (model <> ''),
 embedding real[] NOT NULL CHECK (cardinality(embedding)>0)
);
CREATE OR REPLACE FUNCTION akasha_subordinates(reader_key text)
RETURNS SETOF text LANGUAGE sql STABLE PARALLEL SAFE AS $$
 SELECT w.operator_key FROM operators r JOIN units ru ON ru.unit_key=r.unit_key
 JOIN units wu ON ru.path @> wu.path JOIN operators w ON w.unit_key=wu.unit_key
 WHERE r.operator_key=reader_key AND r.elevation>w.elevation
$$;

CREATE OR REPLACE FUNCTION akasha_visible(reader_key text, writer_key text, visibility text, minimum smallint)
RETURNS boolean LANGUAGE sql STABLE PARALLEL SAFE AS $$
 SELECT visibility='company' OR writer_key=reader_key OR
    (visibility='up' AND minimum <= (SELECT elevation FROM operators WHERE operator_key=reader_key)
     AND writer_key = ANY(ARRAY(SELECT akasha_subordinates(reader_key))))
$$;

-- Both the raw candidate scan and final scoring must start at this fence.
-- Paper boats are private handoffs, never ordinary Recall results.
CREATE OR REPLACE FUNCTION akasha_recallable(reader_room text, reader_key text)
RETURNS SETOF memories LANGUAGE sql STABLE PARALLEL SAFE AS $$
    SELECT m.*
    FROM memories m
    JOIN spirits s ON s.room = m.room AND s.status = 'active'
    WHERE m.room = reader_room AND m.authority_state = 'active'
      AND m.kind <> 'paper-boat'
      AND EXISTS (SELECT FROM operators WHERE operator_key = reader_key)
      -- Keep the InitPlans outside scalar functions invoked once per memory.
      AND (m.operator_key IS NULL OR m.scope='company' OR m.operator_key=reader_key
           OR (m.scope='up'
               AND m.min_elevation <= (SELECT elevation FROM operators WHERE operator_key=reader_key)
               AND m.operator_key = ANY(ARRAY(SELECT akasha_subordinates(reader_key)))))
$$;

-- One room's catalogue plus the imported House catalogue, which every room reads.
-- The importer alone writes slug 'legacy-<id>'; those rows belong to a retired room.
-- A room's current document hides the imported one with the same identity.
CREATE OR REPLACE FUNCTION akasha_designs(reader_room text, history boolean)
RETURNS SETOF design_documents LANGUAGE sql STABLE PARALLEL SAFE AS $$
    SELECT d.*
    FROM design_documents d
    WHERE (d.room = reader_room OR d.slug = 'legacy-' || d.id)
      AND (history OR (d.authority_state = 'active' AND (d.room = reader_room OR NOT EXISTS (
          SELECT FROM design_documents own
          WHERE own.room = reader_room AND own.authority_state = 'active'
            AND own.body_json->>'system' = d.body_json->>'system'
            AND own.body_json->>'doc_type' = d.body_json->>'doc_type'
            AND own.body_json->>'name' = d.body_json->>'name'))))
$$;

CREATE OR REPLACE FUNCTION akasha_tokens(source_text text)
RETURNS text[] LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
 SELECT array_remove(regexp_split_to_array(lower(source_text), '[^[:alnum:]_+#-]+'), '')
$$;
