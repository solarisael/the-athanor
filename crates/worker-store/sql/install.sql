CREATE TABLE IF NOT EXISTS worker_notebooks (
    entry_id    BIGSERIAL PRIMARY KEY,
    room        TEXT NOT NULL REFERENCES spirits(room),
    book_id     TEXT NOT NULL,
    familiar    TEXT,
    body        TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS worker_notebooks_room_book_entry_idx
    ON worker_notebooks (room, book_id, entry_id);
