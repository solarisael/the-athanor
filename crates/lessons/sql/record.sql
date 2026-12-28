WITH hits AS (
    SELECT * FROM jsonb_to_recordset($1) AS h(
        lesson_id bigint, surface_index int, surface text, tool_name text, path text,
        pattern_kind text, matched_pattern text, match_start bigint, urgency text)
), history AS (
    SELECT lesson_id, count(*) AS fires,
           max(turn_seq) FILTER (WHERE session_id = $3) AS last_fire_turn,
           max(fired_at) FILTER (WHERE session_id = $3) AS last_fire
    FROM lesson_trigger_events e JOIN hits USING (lesson_id) WHERE room = $2 GROUP BY lesson_id
), recorded AS (
    INSERT INTO lesson_trigger_events
        (lesson_id,room,session_id,turn_seq,surface,tool_name,path,pattern_kind,matched_pattern,urgency)
    SELECT lesson_id,$2,$3,$4::bigint,surface,tool_name,path,pattern_kind,matched_pattern,urgency
    FROM hits LEFT JOIN history USING (lesson_id) JOIN lessons ON id = lesson_id
    WHERE CASE WHEN pattern_kind = 'surface' THEN last_fire IS NULL
               ELSE last_fire_turn IS NULL OR $4 - last_fire_turn >=
                   coalesce((trigger_spec #>> '{trigger,repeat_cooldown_turns}')::bigint, 3)
          END
    RETURNING lesson_id
)
SELECT l.*, surface_index, pattern_kind, matched_pattern, match_start, coalesce(fires,0)+1 AS fires
FROM recorded JOIN hits USING (lesson_id) LEFT JOIN history USING (lesson_id)
JOIN lessons l ON l.id = lesson_id ORDER BY surface_index, l.id
