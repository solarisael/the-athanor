-- Neither document frequencies nor average lengths may reveal hidden rows.
WITH terms AS MATERIALIZED (
    SELECT DISTINCT term FROM unnest(akasha_tokens($3)) term
    WHERE length(term) >= 2 AND term ~ '[[:alnum:]]'
      AND term !~ '^(k{3,}|(ha|he|hi|ah|eh|ja|je|rs|ks){2,}h?)$'
      AND term <> ALL(regexp_split_to_array(
        'an and are as at be been but by da das de do dos em for from had has have if in is it its na nas no nos of on or os para por que se so than that the their them then this to um uma was we were with you
         about actually again all also am any around ass basically being bro can cant could damn did didnt does doesnt doing dont dude dummy even ever exactly fuck fucking get gonna got gotta he her here hey him his hmm how im into isnt ive just kek kinda know like literally ll lmao lmfao lol man many maybe me much my nah never now oh ok okay our owo pretty probably quite re really rofl she shit should some something sorta still stuff sure thats there these they thing things think those too uh us uwu ve very wanna well what whats when where which who why will would xd yeah yep yes your youre
         acho aí assim cara coisa coisas ela elas ele eles entao então essa esse eu foi gente isso isto já kk lá mano mas mesmo meu minha muito nao não ne né nem porque pq pra sei sim ta tá tambem também tb tem ter tipo vc voce você', '\s+'))
), probe AS MATERIALIZED (
    -- Skip stopword-only input. A runtime search key keeps the GIN probe
    -- independent of how many trigrams a long literal contains at plan time.
    SELECT $3::text AS phrase WHERE EXISTS (SELECT FROM terms)
), visible AS MATERIALIZED (
    SELECT id, kind, created_at,
           to_char(event_date,'YYYY-MM-DD') = ANY(ARRAY(SELECT term FROM terms)) AS dated
    FROM akasha_recallable($1,$2)
), fuzzy AS MATERIALIZED (
    -- Keep the indexed predicates on the base columns. Only score candidates
    -- joined to the reader's visible corpus; never transfer bodies for filtering.
    SELECT v.id, greatest(word_similarity($3,m.title), word_similarity($3,m.body))::float8 AS lexical_score
    FROM memories m JOIN visible v ON v.id = m.id
    WHERE (SELECT phrase FROM probe) <% m.title OR (SELECT phrase FROM probe) <% m.body
), stats AS (
    SELECT count(*)::float8 AS n,
           greatest(avg(title_len),1)::float8 AS title_avg,
           greatest(avg(body_len),1)::float8 AS body_avg
    FROM visible JOIN akasha_memory_search ON memory_id = id
), matched AS MATERIALIZED (
    SELECT s.* FROM akasha_memory_search s JOIN visible ON id = memory_id
    WHERE title_tokens && (SELECT array_agg(term) FROM terms)
       OR body_tokens && (SELECT array_agg(term) FROM terms)
       OR kind_tokens && (SELECT array_agg(term) FROM terms)
), frequencies AS (
    SELECT memory_id AS id, term, n, count(*) OVER (PARTITION BY term) AS df,
           4 * cardinality(array_positions(title_tokens,term)) / (0.7 + 0.3 * title_len/title_avg)
           + cardinality(array_positions(body_tokens,term)) / (0.25 + 0.75 * body_len/body_avg)
           + 0.5 * cardinality(array_positions(kind_tokens,term)) AS tf
    FROM matched CROSS JOIN stats JOIN terms ON true
    WHERE term = ANY(title_tokens) OR term = ANY(body_tokens) OR term = ANY(kind_tokens)
), bm25f AS (
    SELECT id, sum(ln((n+1)/(df+0.5)) * 2.2 * tf / (1.2+tf) ORDER BY term) AS relevance
    FROM frequencies GROUP BY id
), scores AS MATERIALIZED (
    SELECT m.id, m.kind, m.created_at, coalesce(f.lexical_score,0) AS lexical_score, m.dated,
           coalesce(b.relevance,0) AS bm25f_score, cosine.score AS semantic_score
    FROM visible m LEFT JOIN bm25f b USING (id)
    LEFT JOIN fuzzy f USING (id)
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
    SELECT *, (bm25f_score / (1 + bm25f_score) + GREATEST(
             CASE WHEN dated THEN 1 ELSE 0 END,
             CASE WHEN lexical_score >= 0.30 THEN lexical_score END,
             CASE WHEN semantic_score >= $9::float8 THEN semantic_score END
         ))
         * CASE WHEN kind = ANY($7::text[]) THEN 1.5 ELSE 1.0 END
         * CASE WHEN created_at > now() - interval '30 days' THEN $8::float8 ELSE 1.0 END AS score
    FROM scores
    WHERE dated OR bm25f_score > 0 OR lexical_score >= 0.30 OR semantic_score >= $9::float8
    ORDER BY score DESC, id
    LIMIT $4
)
SELECT m.id, m.title,
       substring(m.body FROM greatest(1, strpos(lower(m.body), lower($3)) - 64) FOR 640) AS excerpt,
       m.kind, m.event_date, r.lexical_score, r.bm25f_score, r.semantic_score, r.score,
       ARRAY(SELECT changed FROM memory_amendments a WHERE a.memory_id=m.id ORDER BY a.id) AS amendments
FROM ranked r JOIN memories m USING (id)
ORDER BY r.score DESC, m.id
