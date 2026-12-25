WITH source AS MATERIALIZED (
    SELECT member.id AS member_id, member.thread_id, member.memory_id, thread.thread_key
    FROM akasha_recallable($1,$2) m
    JOIN memory_thread_members member ON member.memory_id = m.id
    JOIN memory_threads thread ON thread.id = member.thread_id
    WHERE m.id = ANY($3)
), edges AS (
    SELECT source.memory_id, source.thread_key, 'previous'::text AS direction,
           link.previous_member_id AS neighbor_member
    FROM source JOIN memory_thread_links link
      ON link.thread_id = source.thread_id AND link.next_member_id = source.member_id
    UNION ALL
    SELECT source.memory_id, source.thread_key, 'next'::text, link.next_member_id
    FROM source JOIN memory_thread_links link
      ON link.thread_id = source.thread_id AND link.previous_member_id = source.member_id
), ranked AS (
    SELECT edges.memory_id, edges.thread_key, edges.direction, m.id AS neighbor_id, m.title,
           m.body, m.authority_state, m.superseded_by,
           -- 'previous' sorts after 'next', so descending order puts it first.
           row_number() OVER (
               PARTITION BY edges.memory_id
               ORDER BY edges.thread_key, edges.direction DESC, edges.neighbor_member
           ) AS position
    FROM edges
    JOIN memory_thread_members member ON member.id = edges.neighbor_member
    JOIN memories m ON m.id = member.memory_id
    -- Paper boats are private handoffs. Recall never shows them, not even as neighbors.
    WHERE m.kind <> 'paper-boat'
      AND (m.room = $1 OR EXISTS (SELECT FROM akasha_commons_rooms c WHERE c.room = m.room))
      AND (m.operator_key IS NULL
           OR akasha_visible($2, m.operator_key, m.scope, m.min_elevation))
)
SELECT ranked.memory_id, ranked.thread_key AS thread, ranked.direction, ranked.neighbor_id,
       ranked.title, left(ranked.body, 640) AS excerpt, ranked.authority_state,
       -- Never name a successor the reader cannot open.
       (SELECT successor.id FROM memories successor
        WHERE successor.id = ranked.superseded_by
          AND (successor.room = $1 OR EXISTS (SELECT FROM akasha_commons_rooms c WHERE c.room = successor.room))
          AND successor.kind <> 'paper-boat'
          AND (successor.operator_key IS NULL
               OR akasha_visible($2, successor.operator_key, successor.scope,
                                 successor.min_elevation))) AS superseded_by
FROM ranked
WHERE ranked.position <= 6
ORDER BY ranked.memory_id, ranked.position
