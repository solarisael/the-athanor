-- Reserve the v1 serial only for the event's claim. A losing claim may leave
-- a sequence gap, but never an unattributed raw row or a second count.
WITH claimed AS (
    INSERT INTO insula_transition_houses (transition_id, house_id, event_id)
    VALUES (nextval(pg_get_serial_sequence('insula_transitions', 'id')), $1, $2)
    ON CONFLICT (house_id, event_id) DO NOTHING
    RETURNING transition_id, house_id
), recorded AS (
    INSERT INTO insula_transitions
        (id, machine, subject_id, from_state, event_name, to_state, recorded_at)
    SELECT transition_id, $3, $4, $5, $6, $7, $8 FROM claimed
    RETURNING id, machine, from_state, event_name, to_state, recorded_at
)
INSERT INTO insula_transitions_daily AS daily
    (house_id, day, machine, from_state, event_name, to_state, transition_count)
SELECT house_id, (recorded_at AT TIME ZONE 'UTC')::date,
       machine, from_state, event_name, to_state, 1
FROM recorded JOIN claimed ON id = transition_id
ON CONFLICT (house_id, day, machine, from_state, event_name, to_state)
DO UPDATE SET transition_count = daily.transition_count + 1
