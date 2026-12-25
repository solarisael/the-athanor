ALTER TABLE restart_intents
    -- Existing v1 rows have no authenticated process binding. Never invent one.
    ADD COLUMN IF NOT EXISTS workspace text,
    ADD COLUMN IF NOT EXISTS requester_session text,
    ADD COLUMN IF NOT EXISTS requester_instance text,
    ADD COLUMN IF NOT EXISTS resume boolean,
    ADD COLUMN IF NOT EXISTS deadline_at timestamptz,
    ADD COLUMN IF NOT EXISTS lease_hash bytea,
    ADD COLUMN IF NOT EXISTS relaunch_attempt integer NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS successor_proof_hash bytea,
    ADD COLUMN IF NOT EXISTS successor_session text,
    ADD COLUMN IF NOT EXISTS successor_instance text;

CREATE UNIQUE INDEX IF NOT EXISTS restart_one_live_workspace ON restart_intents (workspace)
    WHERE state IN ('requested', 'exiting', 'claimed', 'relaunching');

CREATE TABLE IF NOT EXISTS restart_capabilities (
    principal text NOT NULL,
    room text REFERENCES spirits(room) ON DELETE CASCADE,
    operation text NOT NULL CHECK (operation IN ('request', 'exit', 'verify', 'keeper')),
    digest bytea NOT NULL UNIQUE CHECK (octet_length(digest) = 32),
    PRIMARY KEY (principal, operation),
    CHECK (CASE WHEN operation = 'keeper' THEN room IS NULL
                ELSE room IS NOT NULL AND room = principal END)
);

CREATE TABLE IF NOT EXISTS restart_intent_events (
    sequence bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    intent_id uuid NOT NULL REFERENCES restart_intents(intent_id),
    state text NOT NULL,
    claim_epoch bigint NOT NULL,
    relaunch_attempt integer NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp()
);

CREATE OR REPLACE FUNCTION restart_record_intent_event() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    -- Deadline maintenance is not another exit or launch.
    IF TG_OP = 'UPDATE' AND OLD.state = NEW.state AND OLD.relaunch_attempt = NEW.relaunch_attempt THEN
        RETURN NEW;
    END IF;

    INSERT INTO restart_intent_events (intent_id, state, claim_epoch, relaunch_attempt)
    VALUES (NEW.intent_id, NEW.state, NEW.claim_epoch, NEW.relaunch_attempt);
    RETURN NEW;
END;
$$;

CREATE OR REPLACE TRIGGER restart_intent_event
    AFTER INSERT OR UPDATE ON restart_intents
    FOR EACH ROW EXECUTE FUNCTION restart_record_intent_event();

CREATE OR REPLACE TRIGGER restart_events_append_only
BEFORE UPDATE OR DELETE OR TRUNCATE ON restart_intent_events
FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation();
DROP FUNCTION IF EXISTS restart_refuse_event_mutation();

CREATE OR REPLACE FUNCTION restart_digest_matches(expected bytea, supplied text) RETURNS boolean
LANGUAGE plpgsql IMMUTABLE STRICT AS $$
DECLARE
    actual bytea := sha256(convert_to(supplied, 'UTF8'));
    difference integer := 0;
BEGIN
    FOR i IN 0..31 LOOP
        difference := difference | (get_byte(expected, i) # get_byte(actual, i));
    END LOOP;
    RETURN difference = 0;
END;
$$;

CREATE OR REPLACE FUNCTION restart_guard_credentials() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.workspace IS NULL OR NEW.requester_session IS NULL OR NEW.requester_instance IS NULL
       OR NEW.resume IS NULL OR NEW.deadline_at IS NULL THEN
        RAISE EXCEPTION 'restart requires a workspace, requester, launch mode and deadline';
    END IF;
    IF (NEW.state = 'relaunching') <> (NEW.successor_proof_hash IS NOT NULL)
        OR (NEW.state = 'verified') <> (NEW.successor_session IS NOT NULL)
       OR (NEW.state = 'verified') <> (NEW.successor_instance IS NOT NULL)
       OR octet_length(NEW.successor_proof_hash) <> 32
       OR octet_length(NEW.lease_hash) <> 32
        OR (NEW.state IN ('claimed', 'relaunching')) <> (NEW.lease_hash IS NOT NULL) THEN
        RAISE EXCEPTION 'restart credentials do not match intent state';
    END IF;
    IF NEW.state = 'verified' AND (
        NEW.successor_instance = NEW.requester_instance
        OR (NEW.successor_session = NEW.requester_session) <> NEW.resume
        OR btrim(NEW.successor_session) = '' OR btrim(NEW.successor_instance) = ''
    ) THEN
        RAISE EXCEPTION 'restart successor does not match launch mode or process';
    END IF;

    IF TG_OP = 'INSERT' THEN
        IF NEW.claim_epoch <> 0 OR NEW.relaunch_attempt <> 0 THEN
            RAISE EXCEPTION 'new restart intent cannot have an existing claim or attempt';
        END IF;
        RETURN NEW;
    END IF;

    IF (NEW.intent_id, NEW.room, NEW.workspace, NEW.requester_session, NEW.requester_instance,
        NEW.reason, NEW.resume, NEW.created_at) IS DISTINCT FROM
       (OLD.intent_id, OLD.room, OLD.workspace, OLD.requester_session, OLD.requester_instance,
        OLD.reason, OLD.resume, OLD.created_at) THEN
        RAISE EXCEPTION 'restart request identity is immutable';
    END IF;

    IF NEW.claim_epoch <> OLD.claim_epoch + (NEW.state = 'claimed' AND OLD.state <> 'claimed')::int
       OR (OLD.lease_hash IS NOT NULL AND NEW.lease_hash IS NOT NULL AND OLD.lease_hash <> NEW.lease_hash) THEN
        RAISE EXCEPTION 'restart claim changed outside keeper election';
    END IF;

    IF NEW.state = 'relaunching' AND NEW.successor_proof_hash IS DISTINCT FROM OLD.successor_proof_hash THEN
        IF NEW.relaunch_attempt <> OLD.relaunch_attempt + 1 OR NEW.relaunch_attempt > 2
           OR NEW.lease_hash = NEW.successor_proof_hash THEN
            RAISE EXCEPTION 'restart launch requires a new attempt and distinct proof';
        END IF;
    ELSIF NEW.relaunch_attempt <> OLD.relaunch_attempt
          OR (NEW.state = OLD.state AND NEW.deadline_at > OLD.deadline_at) THEN
        RAISE EXCEPTION 'restart attempt or deadline advanced without a new launch';
    END IF;

    RETURN NEW;
END;
$$;

CREATE OR REPLACE TRIGGER restart_credentials_guard
    BEFORE INSERT OR UPDATE ON restart_intents
    FOR EACH ROW EXECUTE FUNCTION restart_guard_credentials();
