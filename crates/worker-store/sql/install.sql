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

CREATE TABLE IF NOT EXISTS worker_orihon_books (
    room        TEXT NOT NULL REFERENCES spirits(room),
    book_id     TEXT NOT NULL,
    retained    BOOLEAN NOT NULL DEFAULT FALSE,
    expires_at  TIMESTAMPTZ NOT NULL,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (room, book_id)
);

CREATE INDEX IF NOT EXISTS worker_orihon_books_expiry_idx
    ON worker_orihon_books (room, expires_at)
    WHERE NOT retained;

CREATE TABLE IF NOT EXISTS worker_orihon_units (
    room        TEXT NOT NULL,
    book_id     TEXT NOT NULL,
    unit_seq    BIGINT NOT NULL CHECK (unit_seq >= 0),
    body        TEXT NOT NULL,
    sha256      TEXT NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (room, book_id, unit_seq),
    FOREIGN KEY (room, book_id) REFERENCES worker_orihon_books(room, book_id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS worker_orihon_nodes (
    room        TEXT NOT NULL,
    book_id     TEXT NOT NULL,
    level       SMALLINT NOT NULL CHECK (level >= 0),
    start_seq   BIGINT NOT NULL CHECK (start_seq >= 0),
    end_seq     BIGINT NOT NULL CHECK (end_seq >= start_seq),
    summary     TEXT NOT NULL,
    sha256      TEXT NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (room, book_id, level, start_seq, end_seq),
    FOREIGN KEY (room, book_id) REFERENCES worker_orihon_books(room, book_id) ON DELETE CASCADE
);

CREATE OR REPLACE FUNCTION worker_orihon_source(
    r TEXT,
    b TEXT,
    lvl SMALLINT,
    lo BIGINT,
    hi BIGINT
) RETURNS TEXT LANGUAGE plpgsql STABLE AS $$
DECLARE
    mid BIGINT;
    left_hash TEXT;
    right_hash TEXT;
BEGIN
    IF lvl = 0 THEN
        RETURN (
            SELECT sha256 FROM worker_orihon_units
            WHERE room = r AND book_id = b AND unit_seq = lo
        );
    END IF;
    mid := lo + ((hi - lo) / 2);
    SELECT sha256 INTO left_hash FROM worker_orihon_nodes
        WHERE room = r AND book_id = b AND level = lvl - 1 AND start_seq = lo AND end_seq = mid;
    SELECT sha256 INTO right_hash FROM worker_orihon_nodes
        WHERE room = r AND book_id = b AND level = lvl - 1 AND start_seq = mid + 1 AND end_seq = hi;
    IF left_hash IS NULL OR right_hash IS NULL THEN
        RETURN NULL;
    END IF;
    RETURN encode(sha256(convert_to(left_hash || ':' || right_hash, 'UTF8')), 'hex');
END;
$$;
