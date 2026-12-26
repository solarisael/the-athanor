CREATE TABLE IF NOT EXISTS familiar_notes (
    id          BIGSERIAL PRIMARY KEY,
    room        TEXT NOT NULL REFERENCES spirits(room),
    familiar_id TEXT NOT NULL,
    kind        TEXT NOT NULL CHECK (kind IN ('craft', 'anamnesis')),
    body        TEXT NOT NULL,
    project     TEXT,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS familiar_notes_room_familiar_idx
    ON familiar_notes (room, familiar_id, id DESC);

CREATE TABLE IF NOT EXISTS familiar_proposals (
    proposal_id  BIGSERIAL PRIMARY KEY,
    room         TEXT NOT NULL REFERENCES spirits(room),
    familiar_id  TEXT NOT NULL,
    book_id      TEXT NOT NULL,
    candidate_id BIGINT NOT NULL REFERENCES giga_candidates(candidate_id) ON DELETE CASCADE,
    project      TEXT,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS familiar_proposals_room_book_idx
    ON familiar_proposals (room, book_id);
