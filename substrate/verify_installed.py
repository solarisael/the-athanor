"""Replay the frozen v1 proof against the installed database, with M2 input fields."""
import os
from pathlib import Path
import re
import subprocess


def sql(statement):
    return subprocess.run(
        ['psql', '-XqAt', '-v', 'ON_ERROR_STOP=1', os.environ['DATABASE_URL']],
        input=statement, text=True, check=True, stdout=subprocess.PIPE,
    ).stdout.splitlines()


# Check the original tables only: extensions can introduce additional room FKs.
source = Path('crates/hearth/src/machines/spirits.rs').read_text()
rooms = re.search(r'ROOM_SCOPED_TABLES[^=]*=\s*&\[(.*?)\];', source, re.S)[1]
expected = sorted(re.findall(r'"([a-z0-9_]+)"', rooms))
actual = sql("""
    SELECT DISTINCT c.conrelid::regclass::text FROM pg_constraint c
    JOIN proof.v1_tables t ON t.id=c.conrelid
    WHERE c.contype='f' AND c.confrelid='spirits'::regclass ORDER BY 1;
""")
if actual != expected:
    raise SystemExit(f'installed room FK mismatch: {actual} != {expected}')
missing = sql('TABLE proof.baseline EXCEPT TABLE proof.current_guards;')
if missing:
    raise SystemExit(f'v1 guards changed or disabled: {missing}')

# The receipt organ must support one replaceable row per repository, Git tree and proof kind.
sql("""
    BEGIN;
    INSERT INTO proof_receipts(repo_key, git_tree_sha, proof_kind, verdict, command, surface,
                               exit_code, artifact_paths, base_commit_sha, base_tree_sha,
                               red_to_green, recorded_at)
    VALUES ('fixture', repeat('a', 40), 'tests', 'pass', 'cargo test', 'rust', 0, '{}',
            repeat('b', 40), repeat('c', 40), true, now())
    ON CONFLICT (repo_key, git_tree_sha, proof_kind) DO UPDATE SET recorded_at = now();
    ROLLBACK;
""")

# Reuse every negative assertion, transition and append-only probe verbatim.
# Fail on fixture drift rather than silently skipping part of the v1 proof.
script = Path('substrate/verify_schema_v1.sh').read_text()
_, block = script.split("<< 'SQL'\n")
fixtures, _ = block.split('\nSQL\n')


def adapt(old, new):
    global fixtures
    if fixtures.count(old) != 1:
        raise SystemExit(f'v1 fixture changed: {old}')
    fixtures = fixtures.replace(old, new)


adapt("status = 'claimed' WHERE knock_id = hk1", "status = 'claimed', claim_token=gen_random_uuid(), claim_until=now()+interval '30 seconds' WHERE knock_id = hk1")
adapt("INSERT INTO giga_candidates (room, summary) VALUES ('kintsu', 'cand')", """
    INSERT INTO giga_events(room,source_kind,payload,capture_key,capture_session)
    VALUES ('kintsu','conversation_window',jsonb_build_array(jsonb_build_object(
        'id','proof','text','body','role','user','sha256',encode(digest('body','sha256'),'hex'))),'proof','session') RETURNING event_id INTO e1;
    UPDATE giga_events SET queue_state='leased', attempts=1, lease_nonce=gen_random_uuid(), lease_until=now()+interval '1 minute' WHERE event_id=e1;
    UPDATE giga_events SET queue_state='done',lease_nonce=NULL,lease_until=NULL WHERE event_id=e1;
    INSERT INTO giga_candidates(room,summary,event_id,proof_ids) VALUES ('kintsu','cand',e1,ARRAY['proof'])""")
adapt("PERFORM set_config('athanor.giga_review_note'", """PERFORM set_config('athanor.giga_operator','sol',true);
    PERFORM set_config('athanor.giga_review_note'""")
adapt('SELECT count(*) INTO rev_count FROM giga_reviews', """
    INSERT INTO giga_promotion_targets(review_id,memory_id)
    SELECT review_id,m2 FROM giga_reviews WHERE candidate_id=c1;
    SELECT count(*) INTO rev_count FROM giga_reviews""")
adapt("RETURNING quest_id INTO q1;", """RETURNING quest_id INTO q1;
    INSERT INTO docket_items(quest_id,criterion) VALUES(q1,'proof');
    UPDATE docket_quests SET acceptance_digest=docket_policy_digest(q1) WHERE quest_id=q1;""")
adapt("(intent_id, room, reason) VALUES (ri1, 'kintsu', 'upgrade')", """
    (intent_id,room,reason,workspace,requester_session,requester_instance,resume,deadline_at)
    VALUES (ri1,'kintsu','upgrade','work','old','first',false,now()+interval '1 minute')""")
adapt("claim_epoch = 1 WHERE intent_id = ri1", "claim_epoch = 1, lease_hash=digest('lease','sha256') WHERE intent_id = ri1")
adapt("'relaunching' WHERE intent_id = ri1", "'relaunching',relaunch_attempt=1,successor_proof_hash=digest('proof','sha256') WHERE intent_id = ri1")
adapt("'verified' WHERE intent_id = ri1", "'verified',successor_session='next',successor_instance='second',lease_hash=NULL,successor_proof_hash=NULL WHERE intent_id = ri1")
adapt("    INSERT INTO spell_casts (cast_id, room, spell_id, honesty, phase, bounces, target_digest)\n    VALUES (sc1, 'kintsu', 'locust', 'primary', 'delivered', 0, repeat('a', 64));", """
    INSERT INTO spells(spell_id,scope,definition) VALUES ('locust','house','{"id":"locust","version":"1","bounceCap":1,"roles":{}}');
    INSERT INTO spell_casts(cast_id,room,spell_id,honesty,phase,bounces,target_digest,registry_scope,receipt)
    SELECT sc1,'kintsu','locust','primary','delivered',0,repeat('a',64),'house',
        jsonb_build_object('policy',to_jsonb(p),'decision','{"outcome":"delivered"}'::jsonb,
            'evidence','{"manifest_targets":1,"covered":1,"not_covered":0,"bad_quotes":0,"findings":0,"verifier":{"status":"passed","clean_sampled":1}}'::jsonb)
    FROM spell_cast_policy('kintsu','locust') p;""")
adapt("(eval_id, spell_id, verdict, scorecard) VALUES (se1, 'locust', 'allow', '{}'::jsonb)", """(eval_id,spell_id,verdict,scorecard,registry_scope,git_sha)
    VALUES(se1,'locust','allow','{"fidelityOk":true,"coverageOk":true,"fallbackOk":true,"trials":1,
        "fpBps":0,"baseFpBps":0,"recallBps":10000,"baseRecallBps":10000}','house','abcdef0')""")
adapt("'hello', repeat('a', 64)", "'hello', encode(digest('hello','sha256'),'hex')")
adapt("'sum', repeat('a', 64)", """'sum', encode(digest('0:0:' || encode(digest('hello','sha256'),'hex') || ':' || encode(digest('sum','sha256'),'hex'),'sha256'),'hex')""")
sql(fixtures)
print('INSTALLED_V1_GUARDS_FKS_AND_TRANSITIONS_OK')
