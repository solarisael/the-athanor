DO $$ BEGIN
    IF NOT EXISTS (SELECT FROM effective_spells('garden') WHERE spell_id = 'survey' AND NOT enabled
                   AND scope = 'garden' AND definition->>'version' = '2' AND NOT definition ? 'gitSha')
       OR NOT EXISTS (SELECT FROM spell_cast_policy('study', 'survey') WHERE enabled AND NOT strict_models
                      AND registry_scope = 'house' AND max_bounces = 2 AND git_sha = 'b1d147a')
       OR NOT EXISTS (SELECT FROM effective_spell_tiers('study') WHERE tier = 'scout' AND scope = 'study'
                      AND chain_json = '["openai/gpt-4.1-mini","openai/gpt-4.1"]'::jsonb
                      AND updated_at = '2026-10-02 12:00Z')
       OR NOT EXISTS (SELECT FROM effective_spell_tiers('garden') WHERE tier = 'scout' AND strict_models
                      AND scope = 'house' AND chain_json = '["openai/gpt-4.1"]'::jsonb) THEN
        RAISE EXCEPTION 'spell or tier override changed';
    END IF;

    IF NOT EXISTS (
        SELECT FROM spirits r JOIN spellbook_pages b ON b.scope_key=r.room
        JOIN named_entities n ON n.owner=r.room
        JOIN spell_casts c ON c.room=r.room AND c.registry_scope=r.room
        CROSS JOIN LATERAL effective_spells(r.room) s
        CROSS JOIN LATERAL effective_spell_tiers(r.room) t
        WHERE r.spirit_name='Navigator' AND r.room LIKE 'legacy-room-%' AND r.room <> 'legacy-room-1'
          AND b.body_json='{"spells":["survey"]}' AND n.id=7201 AND n.term_key='Compass'
          AND s.scope=r.room AND s.spell_id='survey' AND NOT s.definition ? 'gitSha'
          AND t.scope=r.room AND t.tier='scout' AND NOT t.strict_models
          AND c.receipt->'legacy'->>'cast_id'='survey-7007' AND c.phase='delivered'
    ) THEN RAISE EXCEPTION 'room alias lost canon, spellbook, tier or cast policy'; END IF;

    IF (SELECT count(*) FROM spell_casts WHERE spell_id = 'survey') <> 3
       OR NOT EXISTS (SELECT FROM spell_casts WHERE room = 'study' AND spell_id = 'survey'
            AND registry_scope = 'house' AND phase = 'delivered' AND honesty = 'primary' AND bounces = 1
            AND created_at = '2026-10-04 01:02Z'
            AND target_digest = '752c14ea195c92f077286132f098cd3f24a290a83dd520d2ca620b9351a32b79'
            AND receipt @> '{"legacy":{"cast_id":"survey-7001","harness":"omp"},
                "policy":{"strict_models":false,"spell_version":"1"},"decision":{"outcome":"delivered"},
                "evidence":{"manifest_targets":3,"covered":3,"not_covered":0,"findings":2,"bad_quotes":0,
                    "verifier":{"status":"passed","findings_sampled":2,"clean_sampled":1}}}')
       OR NOT EXISTS (SELECT FROM spell_casts WHERE cast_id = '00000000-0000-4000-8000-000000007002'
            AND phase = 'refused' AND honesty = 'silent_fallback'
            AND receipt->'decision' = '{"outcome":"refused","reason":"silent_fallback"}'::jsonb) THEN
        RAISE EXCEPTION 'terminal cast evidence changed';
    END IF;

    IF (SELECT count(*) FROM spell_eval_runs WHERE spell_id = 'survey') <> 1
       OR NOT EXISTS (SELECT FROM spell_eval_runs WHERE spell_id = 'survey' AND registry_scope = 'house'
            AND git_sha = 'b1d147a' AND verdict = 'allow' AND created_at = '2026-10-05 03:02Z'
            AND scorecard @> '{"trials":5,"minTrials":4,"recallBps":9750,"baseRecallBps":9500,
                "fpBps":0,"baseFpBps":0,"fidelityOk":true,"coverageOk":true,"fallbackOk":true,
                "evidence":{"eval_id":"survey-7005","scorecard":{"status":"graded"}}}') THEN
        RAISE EXCEPTION 'evaluation provenance or metrics changed';
    END IF;

    IF NOT EXISTS (SELECT FROM import_archive WHERE rel = 'spell_casts' AND doc->>'cast_id' = 'survey-7003'
                   AND doc->>'reason' = 'RetryCoverage' AND reason LIKE '%retry%')
       OR NOT EXISTS (SELECT FROM import_archive WHERE rel = 'spell_casts' AND doc->>'cast_id' = 'survey-7004'
                      AND reason LIKE '%digest%')
       OR NOT EXISTS (SELECT FROM import_archive WHERE rel = 'spell_eval_runs' AND doc->>'eval_id' = 'survey-7006'
                      AND doc->>'false_findings' = '2' AND reason LIKE '%rates%') THEN
        RAISE EXCEPTION 'incomplete or nonterminal spell history lost';
    END IF;
END $$;
