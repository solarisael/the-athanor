ALTER TABLE restart_intents
    ADD COLUMN IF NOT EXISTS workspace text NOT NULL,
    ADD COLUMN IF NOT EXISTS requester_session text NOT NULL,
    ADD COLUMN IF NOT EXISTS requester_instance text NOT NULL,
    ADD COLUMN IF NOT EXISTS resume boolean NOT NULL,
    ADD COLUMN IF NOT EXISTS deadline_at timestamptz NOT NULL,
    ADD COLUMN IF NOT EXISTS lease_hash bytea,
    ADD COLUMN IF NOT EXISTS relaunch_attempt integer NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS successor_proof_hash bytea,
    ADD COLUMN IF NOT EXISTS successor_session text;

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
    INSERT INTO restart_intent_events (intent_id, state, claim_epoch, relaunch_attempt)
    VALUES (NEW.intent_id, NEW.state, NEW.claim_epoch, NEW.relaunch_attempt);
    RETURN NEW;
END;
$$;

CREATE OR REPLACE TRIGGER restart_intent_event
    AFTER INSERT OR UPDATE ON restart_intents
    FOR EACH ROW EXECUTE FUNCTION restart_record_intent_event();

CREATE OR REPLACE FUNCTION restart_refuse_event_mutation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'restart_intent_events is append-only';
END;
$$;

CREATE OR REPLACE TRIGGER restart_events_append_only
    BEFORE UPDATE OR DELETE OR TRUNCATE ON restart_intent_events
    FOR EACH STATEMENT EXECUTE FUNCTION restart_refuse_event_mutation();

CREATE OR REPLACE FUNCTION restart_guard_credentials() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (NEW.state = 'relaunching') <> (NEW.successor_proof_hash IS NOT NULL)
        OR (NEW.state = 'verified') <> (NEW.successor_session IS NOT NULL)
        OR (NEW.state IN ('claimed', 'relaunching')) <> (NEW.lease_hash IS NOT NULL) THEN
        RAISE EXCEPTION 'restart credentials do not match intent state';
    END IF;
    IF NEW.state IN ('claimed', 'relaunching', 'verified') AND NEW.claim_epoch = 0 THEN
        RAISE EXCEPTION 'restart claim epoch is missing';
    END IF;
    RETURN NEW;
END;
$$;

CREATE OR REPLACE TRIGGER restart_credentials_guard
    BEFORE INSERT OR UPDATE ON restart_intents
    FOR EACH ROW EXECUTE FUNCTION restart_guard_credentials();
