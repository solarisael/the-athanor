CREATE TABLE IF NOT EXISTS docket_capabilities (
    room TEXT PRIMARY KEY REFERENCES spirits(room) ON UPDATE CASCADE,
    digest BYTEA NOT NULL CHECK (octet_length(digest) = 32)
);

ALTER TABLE docket_goals ADD COLUMN IF NOT EXISTS owner_room TEXT REFERENCES docket_capabilities(room) ON UPDATE CASCADE;
ALTER TABLE docket_goals ADD COLUMN IF NOT EXISTS recurrent BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE docket_quests ADD COLUMN IF NOT EXISTS predecessor_id BIGINT UNIQUE REFERENCES docket_quests(quest_id);
ALTER TABLE docket_quests ADD COLUMN IF NOT EXISTS abandon_reason TEXT;
ALTER TABLE docket_attempts ADD COLUMN IF NOT EXISTS lease_digest BYTEA CHECK (octet_length(lease_digest) = 32);
ALTER TABLE docket_attempts ADD COLUMN IF NOT EXISTS lease_until TIMESTAMPTZ;
ALTER TABLE docket_attempts ADD COLUMN IF NOT EXISTS claim_epoch BIGINT;
ALTER TABLE docket_attempts ADD COLUMN IF NOT EXISTS session_id TEXT;
ALTER TABLE docket_attempts ADD COLUMN IF NOT EXISTS retry_key TEXT;
ALTER TABLE docket_attempts ADD COLUMN IF NOT EXISTS summary TEXT;
CREATE UNIQUE INDEX IF NOT EXISTS docket_claim_retry ON docket_attempts (quest_id, room, session_id, retry_key);

CREATE TABLE IF NOT EXISTS docket_items (
    item_id BIGSERIAL PRIMARY KEY,
    quest_id BIGINT NOT NULL REFERENCES docket_quests(quest_id),
    criterion TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS docket_items_quest ON docket_items (quest_id, item_id);

CREATE TABLE IF NOT EXISTS docket_verdicts (
    attempt_id BIGINT NOT NULL REFERENCES docket_attempts(attempt_id),
    item_id BIGINT NOT NULL REFERENCES docket_items(item_id),
    reviewer TEXT NOT NULL REFERENCES docket_capabilities(room) ON UPDATE CASCADE,
    verdict TEXT NOT NULL CHECK (verdict IN ('met', 'not_applicable', 'rejected')),
    PRIMARY KEY (attempt_id, item_id)
);

CREATE TABLE IF NOT EXISTS docket_progress (
    progress_id BIGSERIAL PRIMARY KEY,
    attempt_id BIGINT NOT NULL REFERENCES docket_attempts(attempt_id),
    body TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);

-- Fixed-width digest comparison; no exit at the first differing byte.
CREATE OR REPLACE FUNCTION docket_digest_matches(expected BYTEA, supplied TEXT) RETURNS BOOLEAN
LANGUAGE plpgsql IMMUTABLE STRICT AS $$
DECLARE
    actual BYTEA := digest(supplied, 'sha256');
    difference INTEGER := 0;
BEGIN
    FOR i IN 0..31 LOOP
        difference := difference | (get_byte(expected, i) # get_byte(actual, i));
    END LOOP;
    RETURN difference = 0;
END;
$$;
