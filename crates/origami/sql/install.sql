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

-- KnockCreate addresses a room, not a channel. Only the recipient can grant admission.
CREATE TABLE IF NOT EXISTS hallway_knock_admission (
    to_room TEXT NOT NULL REFERENCES spirits(room) ON UPDATE CASCADE,
    from_room TEXT NOT NULL REFERENCES spirits(room) ON UPDATE CASCADE,
    PRIMARY KEY (to_room, from_room),
    CHECK (to_room <> from_room)
);

ALTER TABLE hallway_knocks
    ADD COLUMN IF NOT EXISTS claim_token UUID,
    ADD COLUMN IF NOT EXISTS claim_until TIMESTAMPTZ;

CREATE INDEX IF NOT EXISTS hallway_knocks_delivery ON hallway_knocks (to_room, created_at, knock_id)
    WHERE status IN ('pending', 'claimed');
CREATE INDEX IF NOT EXISTS hallway_knocks_expiration ON hallway_knocks (expires_at, knock_id)
    WHERE status IN ('pending', 'claimed', 'started');
