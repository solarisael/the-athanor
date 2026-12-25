ALTER TABLE giga_events
    ADD COLUMN IF NOT EXISTS capture_session TEXT,
    ADD COLUMN IF NOT EXISTS capture_key TEXT,
    ADD COLUMN IF NOT EXISTS lease_nonce UUID,
    ADD COLUMN IF NOT EXISTS lease_until TIMESTAMPTZ;
CREATE UNIQUE INDEX IF NOT EXISTS giga_event_capture ON giga_events (room, capture_session, capture_key);
CREATE UNIQUE INDEX IF NOT EXISTS giga_event_room_binding ON giga_events (event_id, room);
ALTER TABLE giga_candidates ADD COLUMN IF NOT EXISTS proof_ids TEXT[] NOT NULL DEFAULT '{}';
DO $$ BEGIN
    IF NOT EXISTS (SELECT FROM pg_constraint
                   WHERE conname = 'giga_candidate_event_room' AND conrelid = 'giga_candidates'::regclass) THEN
        ALTER TABLE giga_candidates ADD CONSTRAINT giga_candidate_event_room
            FOREIGN KEY (event_id, room) REFERENCES giga_events (event_id, room)
            DEFERRABLE INITIALLY DEFERRED;
    END IF;
END $$;
CREATE TABLE IF NOT EXISTS giga_promotion_targets (
    review_id BIGINT PRIMARY KEY REFERENCES giga_reviews (review_id),
    memory_id BIGINT REFERENCES memories (id),
    lesson_id BIGINT REFERENCES lessons (id),
    CHECK (num_nonnulls(memory_id, lesson_id) = 1)
);

-- Retention removes text, never the turn's classification identity. The first
-- ordinal also owns the capture key, including after the event is purged.
CREATE TABLE IF NOT EXISTS giga_turn_identities (
    room TEXT NOT NULL,
    capture_session TEXT NOT NULL,
    capture_key TEXT NOT NULL,
    source_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL,
    event_id BIGINT NOT NULL,
    capture_digest BYTEA NOT NULL,
    PRIMARY KEY (room, capture_session, source_id),
    CONSTRAINT giga_capture_ordinal UNIQUE (room, capture_session, capture_key, ordinal)
);

CREATE OR REPLACE FUNCTION giga_validate_capture(e giga_events) RETURNS void
LANGUAGE plpgsql AS $$
BEGIN
    IF e.source_kind <> 'conversation_window' OR jsonb_array_length(e.payload) NOT BETWEEN 1 AND 8
       OR EXISTS (
           SELECT FROM jsonb_array_elements(e.payload) item
           WHERE item->>'sha256' IS DISTINCT FROM encode(sha256(convert_to(item->>'text','UTF8')), 'hex')
              OR item->>'text' IS NULL
       ) THEN
        RAISE EXCEPTION 'invalid GIGA capture evidence' USING ERRCODE = 'GG001';
    END IF;

END;
$$;

CREATE OR REPLACE FUNCTION giga_record_capture(e giga_events) RETURNS void
LANGUAGE plpgsql AS $$
DECLARE
    digest BYTEA := sha256(convert_to(e.payload::text, 'UTF8'));
BEGIN
    INSERT INTO giga_turn_identities
        (room, capture_session, capture_key, source_id, ordinal, event_id, capture_digest)
    SELECT e.room, e.capture_session, e.capture_key, item->>'id', n, e.event_id, digest
    FROM jsonb_array_elements(e.payload) WITH ORDINALITY AS sources(item, n)
    ORDER BY item->>'id';
END;
$$;

SELECT giga_validate_capture(e), giga_record_capture(e) FROM giga_events e
WHERE e.capture_key IS NOT NULL AND NOT EXISTS (
    SELECT FROM giga_turn_identities t WHERE t.room = e.room
    AND t.capture_session = e.capture_session AND t.capture_key = e.capture_key AND t.ordinal = 1
);

CREATE OR REPLACE FUNCTION giga_capture_insert() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_WHEN = 'BEFORE' THEN
        PERFORM giga_validate_capture(NEW);
    ELSE
        PERFORM giga_record_capture(NEW);
    END IF;
    RETURN NEW;
END;
$$;

-- Validate even an ON CONFLICT retry, but record identities only for inserted rows.
CREATE OR REPLACE TRIGGER giga_capture_validation BEFORE INSERT ON giga_events
    FOR EACH ROW WHEN (NEW.capture_key IS NOT NULL) EXECUTE FUNCTION giga_capture_insert();
CREATE OR REPLACE TRIGGER giga_capture_identity AFTER INSERT ON giga_events
    FOR EACH ROW WHEN (NEW.capture_key IS NOT NULL) EXECUTE FUNCTION giga_capture_insert();
CREATE OR REPLACE TRIGGER giga_turn_identity_immutable
    BEFORE UPDATE OR DELETE OR TRUNCATE ON giga_turn_identities
    FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation();
CREATE OR REPLACE TRIGGER giga_capture_immutable
    BEFORE UPDATE OF event_id, room, source_kind, capture_session, capture_key, payload ON giga_events
    FOR EACH ROW EXECUTE FUNCTION athanor_reject_mutation();
CREATE OR REPLACE TRIGGER giga_candidate_immutable
    BEFORE UPDATE OF candidate_id, room, event_id, summary, proof_ids OR DELETE ON giga_candidates
    FOR EACH ROW EXECUTE FUNCTION athanor_reject_mutation();

-- Attempts follow the event through retention. Recovery closes the previous
-- attempt before the next lease opens, in the claiming transaction.
CREATE TABLE IF NOT EXISTS giga_event_attempts (
    event_id BIGINT REFERENCES giga_events ON DELETE CASCADE,
    attempt INTEGER NOT NULL CHECK (attempt > 0),
    started_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    finished_at TIMESTAMPTZ,
    outcome TEXT CHECK (outcome IN ('succeeded', 'retry', 'failed', 'lease_expired')),
    PRIMARY KEY (event_id, attempt),
    CHECK ((finished_at IS NULL) = (outcome IS NULL))
);
CREATE UNIQUE INDEX IF NOT EXISTS giga_one_open_attempt
    ON giga_event_attempts (event_id) WHERE finished_at IS NULL;

INSERT INTO giga_event_attempts (event_id, attempt, started_at)
SELECT event_id, attempts, updated_at FROM giga_events
WHERE capture_key IS NOT NULL AND queue_state = 'leased'
ON CONFLICT (event_id, attempt) DO NOTHING;

CREATE OR REPLACE FUNCTION giga_track_attempt() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF (NEW.lease_nonce IS NOT NULL) <> (NEW.queue_state = 'leased')
       OR (NEW.lease_until IS NOT NULL) <> (NEW.queue_state = 'leased') THEN
        RAISE EXCEPTION 'GIGA lease fields must follow queue state';
    END IF;
    IF TG_OP = 'INSERT' THEN
        IF NEW.attempts <> 0 THEN
            RAISE EXCEPTION 'GIGA capture cannot start with prior attempts';
        END IF;
        RETURN NEW;
    END IF;

    IF NEW.queue_state = 'leased' AND OLD.queue_state = 'pending' THEN
        IF NEW.attempts <> OLD.attempts + 1 THEN
            RAISE EXCEPTION 'GIGA claim must advance one attempt';
        END IF;
        INSERT INTO giga_event_attempts (event_id, attempt) VALUES (NEW.event_id, NEW.attempts);
    ELSIF NEW.attempts <> OLD.attempts THEN
        RAISE EXCEPTION 'GIGA attempt changes only on claim';
    ELSIF OLD.queue_state = 'leased' AND NEW.queue_state <> 'leased' THEN
        UPDATE giga_event_attempts
        SET finished_at = clock_timestamp(),
            outcome = CASE WHEN NEW.queue_state = 'done' THEN 'succeeded'
                           WHEN OLD.lease_until <= clock_timestamp() THEN 'lease_expired'
                           WHEN NEW.queue_state = 'pending' THEN 'retry'
                           ELSE 'failed' END
        WHERE event_id = NEW.event_id AND attempt = NEW.attempts AND finished_at IS NULL;
        IF NOT FOUND THEN
            RAISE EXCEPTION 'missing open GIGA attempt';
        END IF;
    END IF;
    RETURN NEW;
END;
$$;

CREATE OR REPLACE TRIGGER giga_track_attempt AFTER INSERT OR UPDATE ON giga_events
    FOR EACH ROW WHEN (NEW.capture_key IS NOT NULL) EXECUTE FUNCTION giga_track_attempt();

-- A candidate can only be born alongside the event it completes.
CREATE OR REPLACE FUNCTION giga_check_candidate() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (
        SELECT FROM giga_events e
        WHERE e.event_id = NEW.event_id AND e.room = NEW.room
          AND e.queue_state = 'done' AND e.xmin = pg_current_xact_id()::xid
          AND e.capture_key IS NOT NULL AND cardinality(NEW.proof_ids) > 0
          AND NEW.proof_ids <@ ARRAY(SELECT item->>'id' FROM jsonb_array_elements(e.payload) item)
    ) THEN
        RAISE EXCEPTION 'GIGA candidate requires evidence from this settlement';
    END IF;
    RETURN NULL;
END;
$$;

DROP TRIGGER IF EXISTS giga_candidate_settlement ON giga_candidates;
CREATE CONSTRAINT TRIGGER giga_candidate_settlement AFTER INSERT ON giga_candidates
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION giga_check_candidate();

DROP TRIGGER IF EXISTS giga_reviews_no_direct_insert ON giga_reviews;
ALTER TABLE giga_reviews ADD COLUMN IF NOT EXISTS promotion_operator TEXT REFERENCES operators(operator_key);

-- Bind the operator before the destination writer runs. A direct INSERT enters
-- at depth one, even if the caller forged the v1 internal marker.
CREATE OR REPLACE FUNCTION giga_bind_review() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF pg_trigger_depth() < 2 THEN
        RAISE EXCEPTION 'GIGA audit requires a candidate transition';
    END IF;
    IF NEW.to_state = 'promoted' THEN
        NEW.promotion_operator := nullif(current_setting('athanor.giga_operator', true), '');
    END IF;
    RETURN NEW;
END;
$$;
CREATE OR REPLACE TRIGGER giga_bind_review BEFORE INSERT ON giga_reviews
    FOR EACH ROW EXECUTE FUNCTION giga_bind_review();

CREATE OR REPLACE TRIGGER giga_target_immutable
    BEFORE UPDATE OR DELETE OR TRUNCATE ON giga_promotion_targets
    FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation();

CREATE OR REPLACE FUNCTION giga_check_promotion() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (
        SELECT FROM giga_reviews r
        JOIN giga_candidates c USING (candidate_id)
        JOIN giga_promotion_targets t USING (review_id)
        LEFT JOIN memories m ON m.id = t.memory_id
        LEFT JOIN lessons l ON l.id = t.lesson_id
        WHERE r.review_id = NEW.review_id AND r.to_state = 'promoted'
          AND ((m.room = c.room AND m.operator_key = r.promotion_operator) OR l.scope = c.room)
    ) THEN
        RAISE EXCEPTION 'GIGA promotion requires a matching review and scoped target';
    END IF;
    RETURN NULL;
END;
$$;

DROP TRIGGER IF EXISTS giga_promoted_requires_target ON giga_reviews;
CREATE CONSTRAINT TRIGGER giga_promoted_requires_target AFTER INSERT ON giga_reviews
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW WHEN (NEW.to_state = 'promoted')
    EXECUTE FUNCTION giga_check_promotion();
DROP TRIGGER IF EXISTS giga_target_requires_promotion ON giga_promotion_targets;
CREATE CONSTRAINT TRIGGER giga_target_requires_promotion AFTER INSERT ON giga_promotion_targets
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION giga_check_promotion();

CREATE OR REPLACE VIEW giga_unreferenced_events AS
SELECT event_id, room, queue_state FROM giga_events e
WHERE NOT EXISTS (SELECT FROM giga_candidates c WHERE c.event_id = e.event_id);
