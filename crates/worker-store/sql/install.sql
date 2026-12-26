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

-- The same columns as orihon_units.
ALTER TABLE worker_orihon_units
    ADD COLUMN IF NOT EXISTS harness text
        CHECK (length(harness) <= 128 AND harness ~ '^[a-z][a-z0-9]*(-[a-z0-9]+)*$'),
    ADD COLUMN IF NOT EXISTS harness_session_id text
        CHECK (length(harness_session_id) BETWEEN 1 AND 256),
    ADD COLUMN IF NOT EXISTS source_turn_id text
        CHECK (length(source_turn_id) BETWEEN 1 AND 256),
    ADD COLUMN IF NOT EXISTS model text;
ALTER TABLE worker_orihon_units ADD COLUMN IF NOT EXISTS said_at timestamptz CHECK (
    (harness IS NULL) = (harness_session_id IS NULL)
    AND (harness IS NOT NULL OR num_nonnulls(source_turn_id, model, said_at) = 0)
);
-- A replayed hook, a retry and an import of the same turn all land on one page.
CREATE UNIQUE INDEX IF NOT EXISTS worker_orihon_units_source_turn
    ON worker_orihon_units (room, book_id, harness, source_turn_id) WHERE source_turn_id IS NOT NULL;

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
    width BIGINT;
    mid BIGINT;
BEGIN
    IF lvl NOT BETWEEN 0 AND 62 THEN
        RAISE EXCEPTION 'invalid task Orihon depth';
    END IF;
    width := 1::bigint << lvl;
    IF lo < 0 OR lo % width <> 0 OR hi - lo <> width - 1 THEN
        RAISE EXCEPTION 'invalid task Orihon span';
    END IF;
    IF lvl = 0 THEN
        RETURN (
            SELECT sha256 FROM worker_orihon_units
            WHERE room = r AND book_id = b AND unit_seq = lo
              AND sha256 = encode(sha256(convert_to(body, 'UTF8')), 'hex')
        );
    END IF;
    mid := lo + width / 2;
    RETURN (
        SELECT encode(sha256(convert_to(l.sha256 || ':' || h.sha256, 'UTF8')), 'hex')
        FROM worker_orihon_nodes l JOIN worker_orihon_nodes h USING (room, book_id, level)
        WHERE l.room = r AND l.book_id = b AND l.level = lvl - 1
          AND l.start_seq = lo AND l.end_seq = mid - 1
          AND h.start_seq = mid AND h.end_seq = hi
    );
END;
$$;
