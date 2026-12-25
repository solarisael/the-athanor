-- Keep both lanes behind a single room, operator and record-state fence.
WITH visible AS MATERIALIZED (
    SELECT m.id, m.title, m.body, m.kind, m.created_at
    FROM memories m
    JOIN spirits s ON s.room = m.room AND s.status = 'active'
    WHERE m.room = $1 AND m.authority_state = 'active'
      AND EXISTS (SELECT FROM operators WHERE operator_key = $2)
      AND akasha_visible($2, m.operator_key, m.scope, m.min_elevation)
), scores AS MATERIALIZED (
    SELECT m.id, m.kind, m.created_at,
           GREATEST(word_similarity($3, m.title), word_similarity($3, m.body))::float8 AS lexical_score,
           cosine.score AS semantic_score
    FROM visible m
    LEFT JOIN akasha_embeddings e ON e.memory_id = m.id AND e.model = $5
         AND cardinality(e.embedding) = cardinality($6::real[])
    LEFT JOIN LATERAL (
        SELECT sum(q * p) / NULLIF(sqrt(sum(q * q) * sum(p * p)), 0) AS score
        FROM unnest($6::real[], e.embedding) AS v(q_real, p_real)
        CROSS JOIN LATERAL (SELECT q_real::float8 AS q, p_real::float8 AS p) x
        WHERE e.memory_id IS NOT NULL
        HAVING count(p) = cardinality($6::real[])
           AND bool_and(abs(p) < 'Infinity'::float8)
    ) cosine ON e.memory_id IS NOT NULL
), ranked AS (
    SELECT *, GREATEST(
             CASE WHEN lexical_score >= 0.30 THEN lexical_score END,
             CASE WHEN semantic_score >= $9::float8 THEN semantic_score END
         )
         * CASE WHEN kind = ANY($7::text[]) THEN 1.5 ELSE 1.0 END
         * CASE WHEN created_at > now() - interval '30 days' THEN $8::float8 ELSE 1.0 END AS score
    FROM scores
    WHERE lexical_score >= 0.30 OR semantic_score >= $9::float8
    ORDER BY score DESC, id
    LIMIT $4
)
SELECT m.id, m.title, left(m.body, 640) AS excerpt, m.kind,
       r.lexical_score, r.semantic_score, r.score
FROM ranked r JOIN visible m USING (id)
ORDER BY r.score DESC, m.id
