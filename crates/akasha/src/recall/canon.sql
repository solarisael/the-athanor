SELECT id, term_key, entity_type, left(summary, 640) AS summary
FROM named_entities
WHERE owner IN ($1, 'house') AND authority_state = 'active'
  AND EXISTS (SELECT FROM spirits WHERE room = $1 AND status = 'active')
  AND EXISTS (SELECT FROM operators WHERE operator_key = $2)
  AND akasha_visible($2, subject, scope, min_elevation)
  AND word_similarity($3, term_key) >= 0.30
ORDER BY (lower(term_key) = lower($3)) DESC,
         (entity_type = ANY($5::text[])) DESC,
         word_similarity($3, term_key) DESC, term_key, id
LIMIT $4
