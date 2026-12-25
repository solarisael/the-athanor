-- Existing v1 events have no House provenance. Leave them unattributed.
CREATE TABLE IF NOT EXISTS insula_transition_houses (
    transition_id BIGINT PRIMARY KEY REFERENCES insula_transitions(id),
    house_id TEXT NOT NULL
);

-- No event identity can be inferred for pre-existing attributions.
ALTER TABLE insula_transition_houses ADD COLUMN IF NOT EXISTS event_id UUID;
CREATE UNIQUE INDEX IF NOT EXISTS insula_transition_event
    ON insula_transition_houses (house_id, event_id);

CREATE OR REPLACE TRIGGER insula_transition_houses_append_only
    BEFORE UPDATE OR DELETE ON insula_transition_houses
    FOR EACH ROW EXECUTE FUNCTION athanor_reject_mutation();
CREATE OR REPLACE TRIGGER insula_transition_houses_no_truncate
    BEFORE TRUNCATE ON insula_transition_houses
    FOR EACH STATEMENT EXECUTE FUNCTION athanor_reject_mutation();

CREATE TABLE IF NOT EXISTS insula_transitions_daily (
    house_id TEXT NOT NULL,
    day DATE NOT NULL,
    machine TEXT NOT NULL,
    from_state TEXT NOT NULL,
    event_name TEXT NOT NULL,
    to_state TEXT NOT NULL,
    transition_count BIGINT NOT NULL CHECK (transition_count > 0),
    PRIMARY KEY (house_id, day, machine, from_state, event_name, to_state)
);

CREATE TABLE IF NOT EXISTS insula_observations (
    house_id TEXT NOT NULL,
    observed_room TEXT NOT NULL,
    session_id TEXT NOT NULL,
    event_id UUID NOT NULL,
    span_id UUID NOT NULL,
    trace_id UUID NOT NULL,
    parent_span_id UUID CHECK (parent_span_id <> span_id),
    operation TEXT NOT NULL,
    phase TEXT NOT NULL CHECK (phase IN ('start', 'end', 'point', 'drop')),
    outcome TEXT NOT NULL CHECK (outcome IN ('ok', 'refused', 'error', 'timeout', 'cancelled', 'degraded', 'unknown')),
    observed_at TIMESTAMPTZ NOT NULL,
    duration_us BIGINT CHECK (duration_us >= 0),
    PRIMARY KEY (house_id, session_id, event_id)
);

ALTER TABLE insula_observations
    DROP CONSTRAINT IF EXISTS insula_observations_duration_us_check,
    ADD CONSTRAINT insula_observations_duration_us_check
        CHECK (duration_us IS NULL OR (phase <> 'start' AND duration_us BETWEEN 0 AND 86400000000))
        NOT VALID;

CREATE OR REPLACE TRIGGER insula_observations_no_update
    BEFORE UPDATE ON insula_observations
    FOR EACH ROW EXECUTE FUNCTION athanor_reject_mutation();
