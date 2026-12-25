INSERT INTO spells (spell_id, scope, version, git_sha, enabled, definition, created_at, updated_at)
VALUES ('survey', 'house', '1', 'b1d147a', true,
    '{"id":"survey","version":"1","gitSha":"b1d147a","class":"map-reduce",
      "purpose":"Check quotations against the manifest.","bounceCap":2,
      "roles":{"reader":{"tier":"scout","tools":["read"],"promptFile":"reader.md"}},
      "proofCheckers":["file-quote"]}', '2026-10-01 00:00Z', '2026-10-02 10:00Z'),
    ('survey', 'garden', '2', NULL, false,
    '{"id":"survey","version":"2","class":"map-reduce","purpose":"Inspect citations.",
      "roles":{"reader":{"tier":"scout","tools":["read"],"promptFile":"garden.md"}},
      "proofCheckers":["file-quote"],"bounceCap":1}', '2026-10-02 00:00Z', '2026-10-03 12:00Z');

INSERT INTO spell_tier_chains (tier, scope, chain, strict_models, updated_at) VALUES
    ('scout', 'house', '["openai/gpt-4.1"]', true, '2026-10-02 10:00Z'),
    ('scout', 'study', '["openai/gpt-4.1-mini","openai/gpt-4.1"]', false, '2026-10-02 12:00Z');

INSERT INTO spell_casts (cast_id, spell_id, spell_version, git_sha, room, harness, outcome,
    reason, model_honesty, manifest_count, covered_count, not_covered_count, bounces, receipt, created_at)
VALUES
    ('survey-7001', 'survey', '1', 'b1d147a', 'study', 'omp', 'delivered', NULL, 'primary', 3, 3, 0, 1,
     '{"targetDigest":"752c14ea195c92f077286132f098cd3f24a290a83dd520d2ca620b9351a32b79",
       "findings":2,"badQuotes":0,"strictModels":false,"maxBounces":2,
       "verifier":{"kind":"VPassed","sampled":2,"cleanSampled":1}}', '2026-10-04 01:02Z'),
    ('00000000-0000-4000-8000-000000007002', 'survey', '1', 'b1d147a', 'study', 'omp', 'refused',
     'RSilentFallback', 'silent_fallback', 3, 0, 0, 0,
     '{"targetDigest":"752c14ea195c92f077286132f098cd3f24a290a83dd520d2ca620b9351a32b79",
       "findings":0,"badQuotes":0,"verifier":{"kind":"VNotRun"}}', '2026-10-04 02:02Z'),
    ('survey-7003', 'survey', '1', 'b1d147a', 'study', 'omp', 'retry', 'RetryCoverage',
     'primary', 8, 7, 0, 1, '{"run":{"tier":"scout"}}', '2026-10-04 03:02Z'),
    ('survey-7004', 'survey', '1', 'b1d147a', 'study', 'omp', 'delivered', NULL, 'primary', 8, 8, 0, 0,
     '{"run":{"harness":"omp","tier":"scout"},"verifier":{"sampledFindings":2,"bounces":0}}',
     '2026-10-04 04:02Z');

INSERT INTO spirits (room, spirit, operator, summoned_by)
VALUES ('1st-room', 'Navigator', 'reader', 'reader');
INSERT INTO spellbook_pages (scope, page) VALUES ('1st-room', '{"spells":["survey"]}');
INSERT INTO named_entities (id, room, subject, scope, name, kind, summary)
VALUES (7201, '1st-room', 'reader', 'private', 'Compass', 'instrument', 'North');
INSERT INTO spells (spell_id, scope, version, git_sha, enabled, definition)
SELECT spell_id, '1st-room', '3', NULL, true, definition FROM spells WHERE scope='house';
INSERT INTO spell_tier_chains (tier, scope, chain, strict_models)
VALUES ('scout', '1st-room', '["openai/gpt-4.1-mini"]', false);
INSERT INTO spell_casts (cast_id, spell_id, spell_version, room, harness, outcome,
    model_honesty, manifest_count, covered_count, not_covered_count, bounces, receipt)
SELECT 'survey-7007', spell_id, '3', '1st-room', harness, outcome,
    model_honesty, manifest_count, covered_count, not_covered_count, bounces, receipt
FROM spell_casts WHERE cast_id='survey-7001';

INSERT INTO spell_eval_runs (eval_id, spell_id, spell_version, git_sha, verdict, trials, recall_bp,
    false_findings, fidelity_ok, coverage_ok, fallback_ok, scorecard, created_at)
VALUES
    ('survey-7005', 'survey', '1', 'b1d147a', 'allow', 5, 9750, 0, true, true, true,
     '{"mode":"live","status":"graded","trialsCompleted":5,"minTrials":4,
       "aggregate":{"meanRecallBp":9750,"maxFalseFindings":0},
       "baseline":{"minTrials":4,"minRecallBp":9500,"maxFalseFindings":0}}', '2026-10-05 03:02Z'),
    ('survey-7006', 'survey', '1', 'b1d147a', 'block', 5, 9000, 2, false, true, true,
     '{"failedCheck":"fidelity","baseline":{"minTrials":4,"minRecallBp":9500,"maxFalseFindings":0}}',
     '2026-10-05 04:02Z');
