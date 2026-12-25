CREATE TABLE IF NOT EXISTS akasha_embeddings (
 memory_id bigint PRIMARY KEY REFERENCES memories(id) ON DELETE CASCADE,
 model text NOT NULL CHECK (model <> ''),
 embedding real[] NOT NULL CHECK (cardinality(embedding)>0)
);
CREATE OR REPLACE FUNCTION akasha_visible(reader_key text, writer_key text, visibility text, minimum smallint)
RETURNS boolean LANGUAGE sql STABLE PARALLEL SAFE AS $$
 SELECT visibility='company' OR writer_key=reader_key OR (visibility='up' AND EXISTS (
   SELECT FROM operators r JOIN units ru ON ru.unit_key=r.unit_key
   JOIN operators w ON w.operator_key=writer_key JOIN units wu ON wu.unit_key=w.unit_key
   WHERE r.operator_key=reader_key AND ru.path @> wu.path AND r.elevation>w.elevation AND r.elevation>=minimum))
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
      AND akasha_visible(reader_key, m.operator_key, m.scope, m.min_elevation)
$$;
