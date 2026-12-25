CREATE TABLE IF NOT EXISTS paper_boats (
  memory_id bigint PRIMARY KEY REFERENCES memories(id),
  outbox_id bigint UNIQUE NOT NULL REFERENCES crane_outbox(outbox_id),
  source_path text UNIQUE NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS boat_memory_room ON memories(id,room);
CREATE TABLE IF NOT EXISTS boat_inbox (
  room text PRIMARY KEY,
  memory_id bigint NOT NULL REFERENCES paper_boats(memory_id),
  FOREIGN KEY(memory_id,room) REFERENCES memories(id,room) ON UPDATE CASCADE
);
CREATE OR REPLACE VIEW active_boats AS
 SELECT m.room,m.id,m.body,m.operator_key,b.source_path,b.outbox_id,c.digest,c.created_at
 FROM paper_boats b JOIN memories m ON m.id=b.memory_id
 JOIN crane_outbox c ON c.outbox_id=b.outbox_id AND c.room=m.room AND c.record_id=m.id
 WHERE m.kind='paper-boat' AND m.authority_state='active' AND m.scope='private' AND c.lane='boat.ready';
CREATE TABLE IF NOT EXISTS hallway_channels (
    hallway TEXT PRIMARY KEY
);

CREATE TABLE IF NOT EXISTS hallway_members (
    hallway TEXT NOT NULL REFERENCES hallway_channels(hallway),
    room TEXT NOT NULL REFERENCES spirits(room) ON UPDATE CASCADE,
    PRIMARY KEY (hallway, room)
);

CREATE TABLE IF NOT EXISTS hallway_messages (
    sequence BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    hallway TEXT NOT NULL REFERENCES hallway_channels(hallway),
    from_room TEXT NOT NULL REFERENCES spirits(room) ON UPDATE CASCADE,
    request_id UUID NOT NULL,
    thread TEXT,
    body TEXT NOT NULL,
    UNIQUE (from_room, request_id)
);

CREATE INDEX IF NOT EXISTS hallway_messages_history ON hallway_messages (hallway, sequence);

-- The message itself is the retry receipt. Rewriting or removing it reopens the key.
CREATE OR REPLACE TRIGGER hallway_messages_append_only
    BEFORE UPDATE OR DELETE ON hallway_messages
    FOR EACH ROW EXECUTE FUNCTION athanor_reject_mutation();
CREATE OR REPLACE TRIGGER hallway_messages_no_truncate
    BEFORE TRUNCATE ON hallway_messages
    FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation();

-- KnockCreate addresses a room, not a channel. Only the recipient can grant admission.
CREATE TABLE IF NOT EXISTS hallway_knock_admission (
    to_room TEXT NOT NULL REFERENCES spirits(room) ON UPDATE CASCADE,
    from_room TEXT NOT NULL REFERENCES spirits(room) ON UPDATE CASCADE,
    PRIMARY KEY (to_room, from_room),
    CHECK (to_room <> from_room)
);

CREATE OR REPLACE VIEW active_hallway_knock_admission AS
    SELECT a.from_room, a.to_room
    FROM hallway_knock_admission a
    JOIN spirits sender ON sender.room=a.from_room AND sender.status='active'
    JOIN spirits recipient ON recipient.room=a.to_room AND recipient.status='active';

ALTER TABLE hallway_knocks
    ADD COLUMN IF NOT EXISTS claim_token UUID,
    ADD COLUMN IF NOT EXISTS claim_until TIMESTAMPTZ;

CREATE OR REPLACE TRIGGER hallway_knock_request_immutable
    BEFORE UPDATE OF knock_id, from_room, to_room, prompt, created_at, expires_at OR DELETE ON hallway_knocks
    FOR EACH ROW EXECUTE FUNCTION athanor_reject_mutation();
CREATE OR REPLACE TRIGGER hallway_knocks_no_truncate
    BEFORE TRUNCATE ON hallway_knocks
    FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation();

-- A lease can change hands only on recovery, never midway through an open turn.
CREATE OR REPLACE FUNCTION guard_hallway_claim() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.status IN ('pending','expired') THEN
        IF NEW.claim_token IS NOT NULL OR NEW.claim_until IS NOT NULL THEN
            RAISE EXCEPTION 'an unclaimed knock cannot have a lease';
        END IF;
    ELSIF NEW.status IN ('claimed','started') AND
          (NEW.claim_token IS NULL OR NEW.claim_until IS NULL) THEN
        RAISE EXCEPTION 'a live claim requires a token and deadline';
    END IF;

    IF TG_OP = 'UPDATE' THEN
        IF OLD.claim_token IS DISTINCT FROM NEW.claim_token THEN
            IF NEW.status <> 'claimed' OR OLD.claim_until > clock_timestamp() THEN
                RAISE EXCEPTION 'knock claim cannot change hands';
            END IF;
        ELSIF NEW.claim_until > OLD.claim_until THEN
            RAISE EXCEPTION 'a lease extension requires a fresh claim';
        END IF;
    END IF;

    RETURN NEW;
END;
$$;
CREATE OR REPLACE TRIGGER hallway_knock_claim_guard
    BEFORE INSERT OR UPDATE ON hallway_knocks
    FOR EACH ROW EXECUTE FUNCTION guard_hallway_claim();

CREATE INDEX IF NOT EXISTS hallway_knocks_delivery ON hallway_knocks (to_room, created_at, knock_id)
    WHERE status IN ('pending', 'claimed');
CREATE INDEX IF NOT EXISTS hallway_knocks_expiration ON hallway_knocks (expires_at, knock_id)
    WHERE status IN ('pending', 'claimed', 'started');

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
    width bigint := 1::bigint << depth;
    middle bigint;
BEGIN
    IF depth NOT BETWEEN 0 AND 62 OR lo % width <> 0 OR hi - lo <> width - 1 THEN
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
