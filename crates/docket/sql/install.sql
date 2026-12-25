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

-- Preserve the compact, ordered {"criteria":[...]} policy bytes used by receipts.
CREATE OR REPLACE FUNCTION docket_policy_digest(id BIGINT) RETURNS BYTEA
LANGUAGE sql STABLE AS $$
    SELECT digest('{"criteria":' || array_to_json(array_agg(criterion ORDER BY item_id))::text || '}', 'sha256')
    FROM docket_items WHERE quest_id = id
$$;

ALTER TABLE docket_quests ADD COLUMN IF NOT EXISTS acceptance_digest BYTEA;
ALTER TABLE docket_quests ADD COLUMN IF NOT EXISTS mint_session TEXT;
ALTER TABLE docket_quests ADD COLUMN IF NOT EXISTS mint_key TEXT;
CREATE UNIQUE INDEX IF NOT EXISTS docket_mint_retry ON docket_quests (goal_id, mint_session, mint_key);
CREATE UNIQUE INDEX IF NOT EXISTS docket_attempt_epoch ON docket_attempts (quest_id, claim_epoch);
ALTER TABLE docket_attempts ADD COLUMN IF NOT EXISTS submit_key TEXT;
ALTER TABLE docket_attempts ADD COLUMN IF NOT EXISTS yield_key TEXT;
ALTER TABLE docket_attempts ADD COLUMN IF NOT EXISTS summary_digest BYTEA
    GENERATED ALWAYS AS (digest(summary, 'sha256')) STORED;

CREATE TABLE IF NOT EXISTS docket_events (
    event_id BIGSERIAL PRIMARY KEY,
    goal_id BIGINT NOT NULL REFERENCES docket_goals(goal_id),
    quest_id BIGINT REFERENCES docket_quests(quest_id),
    claim_epoch BIGINT,
    previous_state TEXT,
    state TEXT NOT NULL,
    occurred_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX IF NOT EXISTS docket_events_quest ON docket_events (quest_id, event_id);

CREATE OR REPLACE FUNCTION docket_goal_history() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'UPDATE' AND OLD.status <> 'draft'
       AND (OLD.owner_room, OLD.slug, OLD.title, OLD.recurrent)
           IS DISTINCT FROM (NEW.owner_room, NEW.slug, NEW.title, NEW.recurrent) THEN
        RAISE EXCEPTION 'activated goal authority is frozen';
    END IF;
    IF TG_OP = 'INSERT' OR NEW.status <> OLD.status THEN
        INSERT INTO docket_events (goal_id, previous_state, state)
        VALUES (NEW.goal_id, OLD.status, NEW.status);
    END IF;
    RETURN NEW;
END;
$$;
CREATE OR REPLACE TRIGGER docket_goal_history
    AFTER INSERT OR UPDATE ON docket_goals FOR EACH ROW EXECUTE FUNCTION docket_goal_history();

CREATE OR REPLACE FUNCTION docket_quest_history() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'UPDATE' AND OLD.state <> 'draft'
       AND (OLD.goal_id, OLD.room, OLD.slug, OLD.title, OLD.acceptance_digest, OLD.predecessor_id)
           IS DISTINCT FROM (NEW.goal_id, NEW.room, NEW.slug, NEW.title, NEW.acceptance_digest, NEW.predecessor_id) THEN
        RAISE EXCEPTION 'offered quest authority is frozen';
    END IF;
    IF TG_OP = 'UPDATE' AND NEW.state = 'offered' AND OLD.state = 'draft' THEN
        IF NEW.acceptance_digest IS NULL OR NEW.acceptance_digest IS DISTINCT FROM docket_policy_digest(NEW.quest_id) THEN
            RAISE EXCEPTION 'quest activation requires a sealed policy';
        END IF;
    END IF;
    IF TG_OP = 'INSERT' OR NEW.state <> OLD.state THEN
        INSERT INTO docket_events (goal_id, quest_id, claim_epoch, previous_state, state)
        VALUES (NEW.goal_id, NEW.quest_id, NEW.claim_epoch, OLD.state, NEW.state);
    END IF;
    RETURN NEW;
END;
$$;
CREATE OR REPLACE TRIGGER docket_quest_history
    AFTER INSERT OR UPDATE ON docket_quests FOR EACH ROW EXECUTE FUNCTION docket_quest_history();

CREATE OR REPLACE FUNCTION docket_draft_item() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    PERFORM 1 FROM docket_quests WHERE quest_id = NEW.quest_id AND state = 'draft' FOR UPDATE;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'only drafts accept new criteria';
    END IF;
    RETURN NEW;
END;
$$;
CREATE OR REPLACE TRIGGER docket_draft_item
    BEFORE INSERT ON docket_items FOR EACH ROW EXECUTE FUNCTION docket_draft_item();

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

ALTER TABLE docket_verdicts ADD COLUMN IF NOT EXISTS session_id TEXT;
ALTER TABLE docket_verdicts ADD COLUMN IF NOT EXISTS retry_key TEXT;
ALTER TABLE docket_verdicts ADD COLUMN IF NOT EXISTS closes_attempt BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE docket_progress ADD COLUMN IF NOT EXISTS retry_key TEXT;
ALTER TABLE docket_progress ADD COLUMN IF NOT EXISTS body_digest BYTEA
    GENERATED ALWAYS AS (digest(body, 'sha256')) STORED;
CREATE UNIQUE INDEX IF NOT EXISTS docket_progress_retry ON docket_progress (attempt_id, retry_key);

DO $$
DECLARE
    relation TEXT;
BEGIN
    FOREACH relation IN ARRAY ARRAY['docket_items', 'docket_verdicts', 'docket_progress', 'docket_events'] LOOP
        EXECUTE format('CREATE OR REPLACE TRIGGER docket_append_only BEFORE UPDATE OR DELETE ON %I
                        FOR EACH ROW EXECUTE FUNCTION athanor_reject_mutation()', relation);
        EXECUTE format('CREATE OR REPLACE TRIGGER docket_no_truncate BEFORE TRUNCATE ON %I
                        FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation()', relation);
    END LOOP;
END;
$$;

CREATE OR REPLACE FUNCTION docket_visible_quests(reader TEXT) RETURNS SETOF docket_quests
LANGUAGE sql STABLE AS $$
    SELECT q.* FROM docket_quests q JOIN docket_goals g USING (goal_id)
    JOIN spirits s ON s.room = reader AND s.status = 'active'
    WHERE g.owner_room = reader OR (q.state <> 'draft' AND (q.room IS NULL OR q.room = reader))
$$;

CREATE OR REPLACE FUNCTION docket_guard_submission() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF (OLD.quest_id, OLD.room, OLD.session_id, OLD.claim_epoch, OLD.retry_key, OLD.lease_digest)
        IS DISTINCT FROM
       (NEW.quest_id, NEW.room, NEW.session_id, NEW.claim_epoch, NEW.retry_key, NEW.lease_digest) THEN
        RAISE EXCEPTION 'attempt identity is frozen';
    END IF;
    IF OLD.summary IS NOT NULL AND (OLD.summary, OLD.submit_key, OLD.lease_until)
       IS DISTINCT FROM (NEW.summary, NEW.submit_key, NEW.lease_until) THEN
        RAISE EXCEPTION 'submitted work is frozen';
    END IF;
    RETURN NEW;
END;
$$;
CREATE OR REPLACE TRIGGER docket_guard_submission
    BEFORE UPDATE ON docket_attempts FOR EACH ROW EXECUTE FUNCTION docket_guard_submission();

CREATE OR REPLACE FUNCTION docket_guard_verdict() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    PERFORM 1 FROM docket_items i
        JOIN docket_visible_quests(NEW.reviewer) q USING (quest_id)
        JOIN docket_attempts a ON a.quest_id=q.quest_id AND a.claim_epoch=q.claim_epoch
        WHERE i.item_id=NEW.item_id AND a.attempt_id=NEW.attempt_id
          AND q.state='submitted' AND a.state='active' AND a.summary IS NOT NULL
          AND a.room<>NEW.reviewer;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'review requires independent access to the current submission';
    END IF;
    RETURN NEW;
END;
$$;
CREATE OR REPLACE TRIGGER docket_guard_verdict
    BEFORE INSERT ON docket_verdicts FOR EACH ROW EXECUTE FUNCTION docket_guard_verdict();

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
