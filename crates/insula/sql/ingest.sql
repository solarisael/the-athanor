INSERT INTO insula_observations
    (house_id, observed_room, session_id, event_id, span_id, trace_id, parent_span_id,
     operation, phase, outcome, observed_at, duration_us)
SELECT $1, $2, $3, input.event_id, input.span_id, input.trace_id,
       input.parent_span_id, input.operation, input.phase, input.outcome,
       input.observed_at, input.duration_us
FROM jsonb_populate_recordset(NULL::insula_observations, $4) AS input
ORDER BY input.event_id
ON CONFLICT (house_id, session_id, event_id) DO NOTHING
