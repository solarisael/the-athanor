-- Where a turn was said. The digest covers only what was said, so folds do not depend on these.
ALTER TABLE orihon_units
    ADD COLUMN IF NOT EXISTS harness text
        CHECK (length(harness) <= 128 AND harness ~ '^[a-z][a-z0-9]*(-[a-z0-9]+)*$'),
    ADD COLUMN IF NOT EXISTS harness_session_id text
        CHECK (length(harness_session_id) BETWEEN 1 AND 256),
    ADD COLUMN IF NOT EXISTS source_turn_id text
        CHECK (length(source_turn_id) BETWEEN 1 AND 256),
    ADD COLUMN IF NOT EXISTS model text;
ALTER TABLE orihon_units ADD COLUMN IF NOT EXISTS said_at timestamptz CHECK (
    (harness IS NULL) = (harness_session_id IS NULL)
    AND (harness IS NOT NULL OR num_nonnulls(source_turn_id, model, said_at) = 0)
);
-- A replayed hook, a retry and an import of the same turn all land on one page.
CREATE UNIQUE INDEX IF NOT EXISTS orihon_units_source_turn
    ON orihon_units (room, harness, source_turn_id) WHERE source_turn_id IS NOT NULL;

-- Orihon's append-only keys let each write check just its immediate predecessors.
CREATE OR REPLACE FUNCTION orihon_check_unit() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.sha256 <> encode(sha256(convert_to(NEW.body, 'UTF8')), 'hex') THEN
        RAISE EXCEPTION 'Orihon unit digest mismatch';
    END IF;
    IF NEW.unit_seq > 0 AND NOT EXISTS (
        SELECT FROM orihon_units WHERE room = NEW.room AND unit_seq = NEW.unit_seq - 1
    ) THEN
        RAISE EXCEPTION 'missing previous Orihon unit';
    END IF;
    RETURN NEW;
END $$;

CREATE OR REPLACE TRIGGER orihon_unit_source BEFORE INSERT ON orihon_units
    FOR EACH ROW EXECUTE FUNCTION orihon_check_unit();

CREATE OR REPLACE FUNCTION orihon_source(book text, depth smallint, lo bigint, hi bigint)
RETURNS text LANGUAGE plpgsql AS $$
DECLARE
    width bigint;
    middle bigint;
BEGIN
    IF depth NOT BETWEEN 0 AND 62 THEN
        RAISE EXCEPTION 'invalid Orihon depth';
    END IF;
    width := 1::bigint << depth;
    IF lo % width <> 0 OR hi - lo <> width - 1 THEN
        RAISE EXCEPTION 'invalid Orihon span';
    END IF;
    IF depth = 0 THEN
        RETURN (SELECT sha256 FROM orihon_units WHERE room = book AND unit_seq = lo);
    END IF;

    middle := lo + width / 2;
    RETURN (
        SELECT encode(sha256(convert_to(l.sha256 || ':' || r.sha256, 'UTF8')), 'hex')
        FROM orihon_nodes l JOIN orihon_nodes r USING (room, level)
        WHERE l.room = book AND l.level = depth - 1
          AND l.start_seq = lo AND l.end_seq = middle - 1
          AND r.start_seq = middle AND r.end_seq = hi
    );
END $$;

CREATE OR REPLACE FUNCTION orihon_check_node() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    source text := orihon_source(NEW.room, NEW.level, NEW.start_seq, NEW.end_seq);
    idx bigint := NEW.start_seq >> NEW.level;
    body_hash text := encode(sha256(convert_to(NEW.summary, 'UTF8')), 'hex');
    identity_text text := NEW.level || ':' || idx || ':' || source || ':' || body_hash;
BEGIN
    IF octet_length(NEW.summary) NOT BETWEEN 1 AND 16384 OR
       NEW.sha256 IS DISTINCT FROM encode(sha256(convert_to(identity_text, 'UTF8')), 'hex') THEN
        RAISE EXCEPTION 'Orihon node does not match its sources and summary';
    END IF;
    RETURN NEW;
END $$;

CREATE OR REPLACE TRIGGER orihon_node_sources BEFORE INSERT ON orihon_nodes
    FOR EACH ROW EXECUTE FUNCTION orihon_check_node();
