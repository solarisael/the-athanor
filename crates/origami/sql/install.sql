CREATE TABLE IF NOT EXISTS paper_boats (
  memory_id bigint PRIMARY KEY REFERENCES memories(id),
  outbox_id bigint UNIQUE NOT NULL REFERENCES crane_outbox(outbox_id),
  source_path text NOT NULL
);
ALTER TABLE paper_boats DROP CONSTRAINT IF EXISTS paper_boats_source_path_key;
CREATE OR REPLACE TRIGGER paper_boats_append_only BEFORE UPDATE OR DELETE ON paper_boats
 FOR EACH ROW EXECUTE FUNCTION athanor_reject_mutation();
CREATE OR REPLACE TRIGGER paper_boats_no_truncate BEFORE TRUNCATE ON paper_boats
 FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation();

-- The immutable receipt survives archival; only its active path reservation expires.
CREATE TABLE IF NOT EXISTS active_boat_paths (
  source_path text PRIMARY KEY,
  memory_id bigint UNIQUE NOT NULL REFERENCES paper_boats(memory_id)
);
INSERT INTO active_boat_paths
 SELECT b.source_path,b.memory_id FROM paper_boats b JOIN memories m ON m.id=b.memory_id
 WHERE m.authority_state='active' ON CONFLICT(memory_id) DO NOTHING;

CREATE OR REPLACE FUNCTION reserve_boat_path() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  PERFORM 1 FROM memories WHERE id=NEW.memory_id AND authority_state='active' FOR SHARE;
  IF NOT FOUND THEN
    RAISE EXCEPTION 'a new boat needs an active memory';
  END IF;
  INSERT INTO active_boat_paths VALUES (NEW.source_path,NEW.memory_id);
  RETURN NEW;
END;
$$;
CREATE OR REPLACE TRIGGER reserve_boat_path AFTER INSERT ON paper_boats
 FOR EACH ROW EXECUTE FUNCTION reserve_boat_path();

CREATE OR REPLACE FUNCTION release_boat_path() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  DELETE FROM active_boat_paths WHERE memory_id=OLD.id;
  RETURN NEW;
END;
$$;
CREATE OR REPLACE TRIGGER release_boat_path AFTER UPDATE OF authority_state ON memories
 FOR EACH ROW WHEN (OLD.authority_state='active' AND NEW.authority_state<>'active')
 EXECUTE FUNCTION release_boat_path();

ALTER TABLE crane_outbox ADD COLUMN IF NOT EXISTS available_at timestamptz NOT NULL DEFAULT now();
CREATE TABLE IF NOT EXISTS crane_dead_letters (
  room text NOT NULL,
  stream_sequence bigint NOT NULL,
  payload_digest text NOT NULL,
  reason text NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY(room,stream_sequence)
);
CREATE UNIQUE INDEX IF NOT EXISTS boat_memory_room ON memories(id,room);
CREATE TABLE IF NOT EXISTS boat_inbox (
  room text PRIMARY KEY,
  memory_id bigint NOT NULL REFERENCES paper_boats(memory_id),
  FOREIGN KEY(memory_id,room) REFERENCES memories(id,room) ON UPDATE CASCADE
);
-- Readers must filter by scope: this view carries every operator's boats.
-- Replacing a view may only append columns, so new ones go last.
CREATE OR REPLACE VIEW active_boats AS
 SELECT m.room,m.id,m.body,m.operator_key,b.source_path,b.outbox_id,c.digest,c.created_at,
        m.title,m.event_date,m.created_at AS memory_created_at,m.scope
 FROM paper_boats b JOIN memories m ON m.id=b.memory_id
 JOIN crane_outbox c ON c.outbox_id=b.outbox_id AND c.room=m.room AND c.record_id=m.id
 WHERE m.kind='paper-boat' AND m.authority_state='active' AND c.lane='boat.ready';
CREATE TABLE IF NOT EXISTS hallway_channels (
    hallway TEXT PRIMARY KEY
);

CREATE TABLE IF NOT EXISTS hallway_members (
    hallway TEXT NOT NULL REFERENCES hallway_channels(hallway),
    room TEXT NOT NULL REFERENCES spirits(room) ON UPDATE CASCADE,
    PRIMARY KEY (hallway, room)
);

-- Creation names who may join. An invitation alone cannot read or post.
CREATE TABLE IF NOT EXISTS hallway_invitations (
    hallway TEXT NOT NULL REFERENCES hallway_channels(hallway),
    room TEXT NOT NULL REFERENCES spirits(room) ON UPDATE CASCADE,
    PRIMARY KEY (hallway, room)
);

-- The last message a room acknowledged in each thread. '' holds unthreaded messages.
CREATE TABLE IF NOT EXISTS hallway_read_positions (
    hallway TEXT NOT NULL REFERENCES hallway_channels(hallway),
    room TEXT NOT NULL REFERENCES spirits(room) ON UPDATE CASCADE,
    thread TEXT NOT NULL,
    sequence BIGINT NOT NULL,
    PRIMARY KEY (hallway, room, thread)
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

ALTER TABLE hallway_messages
    ADD COLUMN IF NOT EXISTS reply_to BIGINT REFERENCES hallway_messages(sequence);
CREATE INDEX IF NOT EXISTS hallway_replies ON hallway_messages (from_room, reply_to)
    WHERE reply_to IS NOT NULL;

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
    ADD COLUMN IF NOT EXISTS message_sequence BIGINT REFERENCES hallway_messages(sequence),
    ADD COLUMN IF NOT EXISTS claim_token UUID,
    ADD COLUMN IF NOT EXISTS claim_until TIMESTAMPTZ;

CREATE OR REPLACE TRIGGER hallway_knock_request_immutable
    BEFORE UPDATE OF message_sequence, knock_id, from_room, to_room, prompt, created_at, expires_at OR DELETE ON hallway_knocks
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
        ELSIF OLD.claim_until IS DISTINCT FROM NEW.claim_until THEN
            RAISE EXCEPTION 'a lease change requires a fresh claim';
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


CREATE INDEX IF NOT EXISTS completed_knock_letters ON hallway_knocks (to_room, message_sequence)
    WHERE status='completed' AND message_sequence IS NOT NULL;

-- The durable reply or completion is the receipt. A room may answer the same
-- letter more than once; readers test existence rather than counting receipts.
CREATE OR REPLACE VIEW hallway_letter_receipts AS
    SELECT from_room AS room, reply_to AS sequence FROM hallway_messages
    WHERE reply_to IS NOT NULL
    UNION ALL
    SELECT to_room, message_sequence FROM hallway_knocks
    WHERE status='completed' AND message_sequence IS NOT NULL;
