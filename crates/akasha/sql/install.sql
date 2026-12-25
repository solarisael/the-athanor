CREATE TABLE IF NOT EXISTS akasha_embeddings (
 memory_id bigint PRIMARY KEY REFERENCES memories(id) ON DELETE CASCADE,
 model text NOT NULL CHECK (model <> ''),
 embedding real[] NOT NULL CHECK (cardinality(embedding)>0)
);

-- Rooms whose memories every active room may read. No session can embody one.
-- At most one is writable; the importer registers its legacy room as read-only.
CREATE TABLE IF NOT EXISTS akasha_commons_rooms (
 room text PRIMARY KEY REFERENCES spirits(room) ON UPDATE CASCADE,
 writable boolean NOT NULL DEFAULT false
);
CREATE UNIQUE INDEX IF NOT EXISTS akasha_commons_rooms_writable ON akasha_commons_rooms(writable) WHERE writable;

-- Registration is permanent: dropping a marker would let its room be reopened.
CREATE OR REPLACE FUNCTION akasha_guard_commons_room() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'a commons room cannot be unregistered';
    END IF;

    -- A renamed spirit cascades here only after its old key is gone.
    IF TG_OP = 'UPDATE' AND (NEW.writable <> OLD.writable
        OR EXISTS (SELECT FROM spirits WHERE room = OLD.room)) THEN
        RAISE EXCEPTION 'a commons registration is immutable';
    END IF;

    -- The lock makes a concurrent reopen wait, then see this marker.
    PERFORM FROM spirits WHERE room = NEW.room AND status = 'retired' FOR SHARE;

    IF NOT FOUND THEN
        RAISE EXCEPTION 'a commons room must be retired';
    END IF;

    RETURN NEW;
END;
$$;
CREATE OR REPLACE TRIGGER akasha_commons_rooms_guard BEFORE INSERT OR UPDATE OR DELETE ON akasha_commons_rooms
FOR EACH ROW EXECUTE FUNCTION akasha_guard_commons_room();
CREATE OR REPLACE TRIGGER akasha_commons_rooms_no_truncate BEFORE TRUNCATE ON akasha_commons_rooms
FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation();

CREATE OR REPLACE FUNCTION akasha_keep_commons_retired() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT FROM akasha_commons_rooms WHERE room = OLD.room) THEN
        RAISE EXCEPTION 'a commons room cannot be reopened';
    END IF;

    RETURN NEW;
END;
$$;
CREATE OR REPLACE TRIGGER akasha_commons_stays_retired BEFORE UPDATE ON spirits
FOR EACH ROW WHEN (NEW.status <> 'retired') EXECUTE FUNCTION akasha_keep_commons_retired();

-- The writable commons room, created on first use so a fresh install stays empty.
-- Taken names are skipped, never adopted: they belong to a real room or operator.
CREATE OR REPLACE FUNCTION akasha_commons_room() RETURNS text LANGUAGE plpgsql AS $$
DECLARE
    commons text;
    keeper text;
    suffix integer := 0;
BEGIN
    SELECT room INTO commons FROM akasha_commons_rooms WHERE writable;

    IF FOUND THEN
        RETURN commons;
    END IF;

    -- Another first writer may commit while this one waits.
    PERFORM pg_advisory_xact_lock(hashtextextended('akasha_commons_room', 0));
    SELECT room INTO commons FROM akasha_commons_rooms WHERE writable;

    IF FOUND THEN
        RETURN commons;
    END IF;

    -- ':' is outside the operator key grammar, so no session can present this key.
    LOOP
        suffix := suffix + 1;
        keeper := 'system:house-commons' || CASE WHEN suffix > 1 THEN '-' || suffix ELSE '' END;
        INSERT INTO operators(operator_key, display_name) VALUES (keeper, 'House Commons')
        ON CONFLICT DO NOTHING;
        EXIT WHEN FOUND;
    END LOOP;

    suffix := 0;
    LOOP
        suffix := suffix + 1;
        commons := 'house-commons' || CASE WHEN suffix > 1 THEN '-' || suffix ELSE '' END;
        INSERT INTO spirits(room, spirit_name, operator_key) VALUES (commons, 'House Commons', keeper)
        ON CONFLICT DO NOTHING;
        EXIT WHEN FOUND;
    END LOOP;

    UPDATE spirits SET status = 'retired', retired_at = now() WHERE room = commons;
    INSERT INTO akasha_commons_rooms(room, writable) VALUES (commons, true);

    RETURN commons;
END;
$$;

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
    WHERE (m.room = reader_room OR m.room = ANY(ARRAY(SELECT room FROM akasha_commons_rooms)))
      AND m.authority_state = 'active'
      AND EXISTS (SELECT FROM spirits WHERE room = reader_room AND status = 'active')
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

-- Only the refresh trigger writes this table. Recall must join it through akasha_recallable.
CREATE TABLE IF NOT EXISTS akasha_memory_search (
 memory_id bigint PRIMARY KEY REFERENCES memories(id) ON DELETE CASCADE,
 title_tokens text[] NOT NULL,
 body_tokens text[] NOT NULL,
 kind_tokens text[] NOT NULL,
 title_len integer NOT NULL,
 body_len integer NOT NULL
);

-- GIN refuses keys above about 2,700 bytes. A 512-character query cannot name a longer
-- token, so the arrays drop them while the lengths still count them.
CREATE OR REPLACE FUNCTION akasha_searchable_tokens(tokens text[])
RETURNS text[] LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
 SELECT coalesce(array_agg(token ORDER BY position), '{}')
 FROM unnest(tokens) WITH ORDINALITY AS t(token, position)
 WHERE octet_length(token) <= 2048
$$;

CREATE OR REPLACE FUNCTION akasha_refresh_memory_search()
RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
 titles text[] := akasha_tokens(NEW.title);
 bodies text[] := akasha_tokens(NEW.body);
BEGIN
 INSERT INTO akasha_memory_search(memory_id, title_tokens, body_tokens, kind_tokens, title_len, body_len)
 VALUES (NEW.id, akasha_searchable_tokens(titles), akasha_searchable_tokens(bodies),
         akasha_searchable_tokens(akasha_tokens(NEW.kind)), cardinality(titles), cardinality(bodies))
 ON CONFLICT (memory_id) DO UPDATE
 SET title_tokens = EXCLUDED.title_tokens, body_tokens = EXCLUDED.body_tokens,
     kind_tokens = EXCLUDED.kind_tokens, title_len = EXCLUDED.title_len, body_len = EXCLUDED.body_len;
 RETURN NULL;
END;
$$;

-- Creating the trigger locks out writers, so the backfill below cannot miss a row.
CREATE OR REPLACE TRIGGER akasha_memory_search_refresh
AFTER INSERT OR UPDATE OF title, body, kind ON memories
FOR EACH ROW EXECUTE FUNCTION akasha_refresh_memory_search();

-- EXCEPT finishes before the first insert, so the scan never revisits rows added here.
INSERT INTO akasha_memory_search(memory_id, title_tokens, body_tokens, kind_tokens, title_len, body_len)
SELECT m.id, akasha_searchable_tokens(t.titles), akasha_searchable_tokens(t.bodies),
       akasha_searchable_tokens(akasha_tokens(m.kind)), cardinality(t.titles), cardinality(t.bodies)
FROM memories m
CROSS JOIN LATERAL (SELECT akasha_tokens(m.title) AS titles, akasha_tokens(m.body) AS bodies OFFSET 0) t
WHERE m.id IN (SELECT id FROM memories EXCEPT SELECT memory_id FROM akasha_memory_search);

CREATE INDEX IF NOT EXISTS akasha_memory_search_title_gin ON akasha_memory_search USING gin (title_tokens);
CREATE INDEX IF NOT EXISTS akasha_memory_search_body_gin ON akasha_memory_search USING gin (body_tokens);
CREATE INDEX IF NOT EXISTS akasha_memory_search_kind_gin ON akasha_memory_search USING gin (kind_tokens);
CREATE INDEX IF NOT EXISTS akasha_memories_title_trgm ON memories USING gin (title gin_trgm_ops);
CREATE INDEX IF NOT EXISTS akasha_memories_body_trgm ON memories USING gin (body gin_trgm_ops);
