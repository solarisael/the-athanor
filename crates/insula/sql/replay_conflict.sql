SELECT EXISTS (
    SELECT 1
    FROM jsonb_populate_recordset(NULL::insula_observations, $3) AS input
    LEFT JOIN insula_observations AS stored ON stored.house_id = $1
        AND stored.session_id = $2 AND stored.event_id = input.event_id
    WHERE ROW(stored.span_id, stored.trace_id, stored.parent_span_id, stored.operation,
              stored.phase, stored.outcome, stored.observed_at, stored.duration_us)
          IS DISTINCT FROM
          ROW(input.span_id, input.trace_id, input.parent_span_id, input.operation,
              input.phase, input.outcome, input.observed_at, input.duration_us)
)
