#!/usr/bin/env bash
# Exhaustive real PostgreSQL verification + automated Rust-vs-SQL parity proof.
set -euo pipefail

PGDATA="$(mktemp -d /tmp/athanor-v1-pg.XXXXXX)"
cleanup() {
    pg_ctl -D "$PGDATA" -m immediate stop >/dev/null 2>&1 || true
    rm -rf "$PGDATA"
}
trap cleanup EXIT

initdb -D "$PGDATA" -U postgres --auth=trust --no-locale --encoding=UTF8 >/dev/null 2>&1
pg_ctl -D "$PGDATA" -o "-k $PGDATA -h '' -p 55432" -l "$PGDATA/pg.log" start >/dev/null
psql -h "$PGDATA" -p 55432 -U postgres -d postgres -v ON_ERROR_STOP=1 -f substrate/schema_v1.sql >/dev/null

# Extract ROOM_SCOPED_TABLES directly from Rust source (zero hand-duplicated list!)
RUST_ROOM_TABLES="$(python3 - << 'PY'
import re
from pathlib import Path
src = Path("crates/hearth/src/machines/spirits.rs").read_text()
m = re.search(r"ROOM_SCOPED_TABLES[^=]*=\s*&\[(.*?)\];", src, re.S)
tables = sorted(re.findall(r'"([a-z0-9_]+)"', m.group(1)))
print(",".join(tables))
PY
)"

# Query PostgreSQL pg_constraint for EVERY table with a FK referencing spirits(room)
PG_FK_TABLES="$(psql -h "$PGDATA" -p 55432 -U postgres -d postgres -tAc "
SELECT string_agg(DISTINCT conrelid::regclass::text, ',' ORDER BY conrelid::regclass::text)
FROM pg_constraint
WHERE contype = 'f' AND confrelid = 'spirits'::regclass;
")"

if [[ "$RUST_ROOM_TABLES" != "$PG_FK_TABLES" ]]; then
    echo "ROOM_SCOPED_TABLES PARITY FAIL!"
    echo "  Rust spirits.rs: $RUST_ROOM_TABLES"
    echo "  SQL  FKs->spirits: $PG_FK_TABLES"
    exit 1
fi
echo "ROOM_SCOPED_TABLES_FK_PARITY_OK ($RUST_ROOM_TABLES)"

psql -h "$PGDATA" -p 55432 -U postgres -d postgres -v ON_ERROR_STOP=1 << 'SQL'
CREATE OR REPLACE FUNCTION pg_temp.assert_fails(label TEXT, stmt TEXT) RETURNS void
LANGUAGE plpgsql AS $$
BEGIN
    EXECUTE stmt;
    RAISE EXCEPTION 'EXPECTED FAILURE BUT SUCCEEDED: % (%)', label, stmt;
EXCEPTION WHEN OTHERS THEN
    IF SQLERRM LIKE 'EXPECTED FAILURE BUT SUCCEEDED:%' THEN
        RAISE;
    END IF;
END;
$$;

DO $$
DECLARE
    m1 BIGINT; m2 BIGINT; m3 BIGINT;
    ne1 BIGINT; ne2 BIGINT;
    dd1 BIGINT; dd2 BIGINT;
    g1 BIGINT; q1 BIGINT; a1 BIGINT;
    e1 BIGINT; c1 BIGINT; co1 BIGINT;
    rev_count INT;
    sw1 UUID := '550e8400-e29b-41d4-a716-446655440010';
    sw2 UUID := '550e8400-e29b-41d4-a716-446655440015';
    wi1 UUID := '550e8400-e29b-41d4-a716-446655440011';
    wi2 UUID := '550e8400-e29b-41d4-a716-446655440012';
    ri1 UUID := '550e8400-e29b-41d4-a716-446655440020';
    hk1 UUID := '550e8400-e29b-41d4-a716-446655440030';
    sc1 UUID := '550e8400-e29b-41d4-a716-446655440040';
    se1 UUID := '550e8400-e29b-41d4-a716-446655440041';
BEGIN
    INSERT INTO operators (operator_key, display_name, elevation) VALUES ('sol', 'Sol', 10);
    INSERT INTO spirits (room, spirit_name, operator_key) VALUES ('kintsu', 'Kintsu', 'sol'), ('kodo', 'Kodo', 'sol');

    -- Spirits
    PERFORM pg_temp.assert_fails('spirit direct retired',
        $q$INSERT INTO spirits (room, spirit_name, operator_key, status, retired_at) VALUES ('tuner','Tuner','sol','retired',NOW())$q$);
    UPDATE spirits SET status = 'retired', retired_at = NOW() WHERE room = 'kodo';
    UPDATE spirits SET status = 'active', retired_at = NULL WHERE room = 'kodo';

    -- Memories, Named Entities, Design Docs (real A<->B cycle + terminal edit + direct insert)
    INSERT INTO memories (room, operator_key, title, body) VALUES ('kintsu', 'sol', 'M1', 'b1') RETURNING id INTO m1;
    INSERT INTO memories (room, operator_key, title, body) VALUES ('kintsu', 'sol', 'M2', 'b2') RETURNING id INTO m2;
    INSERT INTO memories (room, operator_key, title, body) VALUES ('kintsu', 'sol', 'M3', 'b3') RETURNING id INTO m3;
    UPDATE memories SET authority_state = 'superseded', superseded_by = m2 WHERE id = m1;
    PERFORM pg_temp.assert_fails('memories A<->B cycle', format('UPDATE memories SET authority_state = ''superseded'', superseded_by = %s WHERE id = %s', m1, m2));
    PERFORM pg_temp.assert_fails('memories terminal body edit', format('UPDATE memories SET body = ''hacked'' WHERE id = %s', m1));
    PERFORM pg_temp.assert_fails('memories terminal superseded_by edit', format('UPDATE memories SET superseded_by = %s WHERE id = %s', m3, m1));
    PERFORM pg_temp.assert_fails('memories direct insert superseded', format('INSERT INTO memories (room, title, body, authority_state, superseded_by) VALUES (''kintsu'',''x'',''y'',''superseded'',%s)', m2));

    INSERT INTO named_entities (owner, term_key, entity_type, summary) VALUES ('house', 'Athanor', 'project', 's1') RETURNING id INTO ne1;
    INSERT INTO named_entities (owner, term_key, entity_type, summary) VALUES ('house', 'Athanor2', 'project', 's2') RETURNING id INTO ne2;
    UPDATE named_entities SET authority_state = 'superseded', superseded_by = ne2 WHERE id = ne1;
    PERFORM pg_temp.assert_fails('named_entities A<->B cycle', format('UPDATE named_entities SET authority_state = ''superseded'', superseded_by = %s WHERE id = %s', ne1, ne2));

    INSERT INTO design_documents (room, slug, title, body_json) VALUES ('kintsu', 'doc-a', 'A', '{}'::jsonb) RETURNING id INTO dd1;
    INSERT INTO design_documents (room, slug, title, body_json) VALUES ('kintsu', 'doc-b', 'B', '{}'::jsonb) RETURNING id INTO dd2;
    UPDATE design_documents SET authority_state = 'archived', archived_at = NOW() WHERE id = dd1;
    PERFORM pg_temp.assert_fails('design_documents supersede into archived', format('UPDATE design_documents SET authority_state = ''superseded'', superseded_by = %s WHERE id = %s', dd1, dd2));

    -- Hallway knocks
    PERFORM pg_temp.assert_fails('knock direct completed',
        $q$INSERT INTO hallway_knocks (knock_id, from_room, to_room, status, prompt, expires_at) VALUES ('550e8400-e29b-41d4-a716-446655440039','kodo','kintsu','completed','hi',NOW()+interval '1m')$q$);
    INSERT INTO hallway_knocks (knock_id, from_room, to_room, prompt, expires_at) VALUES (hk1, 'kodo', 'kintsu', 'hi', NOW() + interval '5 minutes');
    PERFORM pg_temp.assert_fails('knock pending -> completed', format('UPDATE hallway_knocks SET status = ''completed'' WHERE knock_id = %L', hk1));
    UPDATE hallway_knocks SET status = 'claimed' WHERE knock_id = hk1;
    PERFORM pg_temp.assert_fails('knock claimed -> completed', format('UPDATE hallway_knocks SET status = ''completed'' WHERE knock_id = %L', hk1));
    UPDATE hallway_knocks SET status = 'started' WHERE knock_id = hk1;
    UPDATE hallway_knocks SET status = 'completed' WHERE knock_id = hk1;
    PERFORM pg_temp.assert_fails('knock terminal edit', format('UPDATE hallway_knocks SET prompt = ''x'' WHERE knock_id = %L', hk1));

    -- Crane outbox (illegal transitions + monotonic attempts + terminal freeze)
    INSERT INTO crane_outbox (room, lane, record_id, digest) VALUES ('kintsu', 'boat', 1, repeat('a', 64)) RETURNING outbox_id INTO co1;
    PERFORM pg_temp.assert_fails('crane pending -> published', format('UPDATE crane_outbox SET state = ''published'' WHERE outbox_id = %s', co1));
    UPDATE crane_outbox SET state = 'leased', attempts = 1 WHERE outbox_id = co1;
    PERFORM pg_temp.assert_fails('crane attempts decrease', format('UPDATE crane_outbox SET attempts = 0 WHERE outbox_id = %s', co1));
    UPDATE crane_outbox SET state = 'published' WHERE outbox_id = co1;
    PERFORM pg_temp.assert_fails('crane published -> pending', format('UPDATE crane_outbox SET state = ''pending'' WHERE outbox_id = %s', co1));

    -- GIGA events & candidates & D5 atomic review audit binding!
    INSERT INTO giga_events (room, source_kind, payload) VALUES ('kintsu', 'turn', '{}'::jsonb) RETURNING event_id INTO e1;
    PERFORM pg_temp.assert_fails('giga pending -> done', format('UPDATE giga_events SET queue_state = ''done'' WHERE event_id = %s', e1));
    PERFORM pg_temp.assert_fails('giga delete pending', format('DELETE FROM giga_events WHERE event_id = %s', e1));
    PERFORM pg_temp.assert_fails('giga truncate', 'TRUNCATE giga_events');
    UPDATE giga_events SET queue_state = 'leased', attempts = 1 WHERE event_id = e1;
    UPDATE giga_events SET queue_state = 'done' WHERE event_id = e1;
    PERFORM pg_temp.assert_fails('giga done -> leased', format('UPDATE giga_events SET queue_state = ''leased'' WHERE event_id = %s', e1));
    DELETE FROM giga_events WHERE event_id = e1;

    INSERT INTO giga_candidates (room, summary) VALUES ('kintsu', 'cand') RETURNING candidate_id INTO c1;
    -- Direct rogue INSERT into giga_reviews MUST FAIL (D5)
    PERFORM pg_temp.assert_fails('giga_reviews direct insert blocked', format('INSERT INTO giga_reviews (candidate_id, from_state, to_state) VALUES (%s, ''pending'', ''promoted'')', c1));
    -- Updating giga_candidates automatically inserts matching giga_reviews row!
    PERFORM set_config('athanor.giga_review_note', 'looks good', true);
    UPDATE giga_candidates SET review_state = 'promoted' WHERE candidate_id = c1;
    SELECT count(*) INTO rev_count FROM giga_reviews WHERE candidate_id = c1 AND from_state = 'pending' AND to_state = 'promoted' AND note = 'looks good';
    IF rev_count <> 1 THEN RAISE EXCEPTION 'GIGA D5 trigger did not emit review row (got %)', rev_count; END IF;
    PERFORM pg_temp.assert_fails('giga_candidates promoted -> curio', format('UPDATE giga_candidates SET review_state = ''curio'' WHERE candidate_id = %s', c1));

    -- Docket goals, quests, attempts (including illegal transitions!)
    INSERT INTO docket_goals (slug, title, status) VALUES ('g-1', 'G1', 'draft') RETURNING goal_id INTO g1;
    PERFORM pg_temp.assert_fails('goal draft -> completed', format('UPDATE docket_goals SET status = ''completed'' WHERE goal_id = %s', g1));
    UPDATE docket_goals SET status = 'active' WHERE goal_id = g1;
    INSERT INTO docket_quests (goal_id, slug, title) VALUES (g1, 'q-1', 'Q1') RETURNING quest_id INTO q1;
    PERFORM pg_temp.assert_fails('quest draft -> claimed', format('UPDATE docket_quests SET state = ''claimed'' WHERE quest_id = %s', q1));
    UPDATE docket_quests SET state = 'offered' WHERE quest_id = q1;
    PERFORM pg_temp.assert_fails('quest offered -> settled', format('UPDATE docket_quests SET state = ''settled'' WHERE quest_id = %s', q1));
    UPDATE docket_quests SET state = 'claimed', claim_epoch = 1 WHERE quest_id = q1;
    INSERT INTO docket_attempts (quest_id, room) VALUES (q1, 'kintsu') RETURNING attempt_id INTO a1;
    UPDATE docket_attempts SET state = 'settled' WHERE attempt_id = a1;
    PERFORM pg_temp.assert_fails('docket_attempts settled -> active', format('UPDATE docket_attempts SET state = ''active'' WHERE attempt_id = %s', a1));
    UPDATE docket_quests SET state = 'submitted' WHERE quest_id = q1;
    UPDATE docket_quests SET state = 'refused' WHERE quest_id = q1;
    UPDATE docket_quests SET state = 'offered' WHERE quest_id = q1;
    UPDATE docket_quests SET state = 'claimed', claim_epoch = 2 WHERE quest_id = q1;
    UPDATE docket_quests SET state = 'submitted' WHERE quest_id = q1;
    UPDATE docket_quests SET state = 'settled' WHERE quest_id = q1;
    PERFORM pg_temp.assert_fails('quest settled -> offered', format('UPDATE docket_quests SET state = ''offered'' WHERE quest_id = %s', q1));
    UPDATE docket_goals SET status = 'archived' WHERE goal_id = g1;
    PERFORM pg_temp.assert_fails('goal archived -> active', format('UPDATE docket_goals SET status = ''active'' WHERE goal_id = %s', g1));

    -- Restart intents
    PERFORM pg_temp.assert_fails('restart direct verified',
        $q$INSERT INTO restart_intents (intent_id, room, state, reason) VALUES ('550e8400-e29b-41d4-a716-446655440029','kintsu','verified','x')$q$);
    INSERT INTO restart_intents (intent_id, room, reason) VALUES (ri1, 'kintsu', 'upgrade');
    PERFORM pg_temp.assert_fails('restart requested -> claimed', format('UPDATE restart_intents SET state = ''claimed'' WHERE intent_id = %L', ri1));
    UPDATE restart_intents SET state = 'exiting' WHERE intent_id = ri1;
    UPDATE restart_intents SET state = 'claimed', claim_epoch = 1 WHERE intent_id = ri1;
    UPDATE restart_intents SET state = 'relaunching' WHERE intent_id = ri1;
    UPDATE restart_intents SET state = 'verified' WHERE intent_id = ri1;
    PERFORM pg_temp.assert_fails('restart verified -> failed', format('UPDATE restart_intents SET state = ''failed'' WHERE intent_id = %L', ri1));

    -- Worker swarms & instances (L8 disposal, insert, AND swarm_id reparenting!)
    INSERT INTO worker_swarms (swarm_id, room) VALUES (sw1, 'kintsu'), (sw2, 'kintsu');
    UPDATE worker_swarms SET state = 'disposed' WHERE swarm_id = sw2;
    INSERT INTO worker_instances (instance_id, swarm_id) VALUES (wi1, sw1);
    UPDATE worker_instances SET phase = 'starting' WHERE instance_id = wi1;
    UPDATE worker_instances SET phase = 'working' WHERE instance_id = wi1;
    PERFORM pg_temp.assert_fails('worker reparent into disposed swarm (L8)', format('UPDATE worker_instances SET swarm_id = %L WHERE instance_id = %L', sw2, wi1));
    PERFORM pg_temp.assert_fails('swarm dispose with active worker (L8)', format('UPDATE worker_swarms SET state = ''disposed'' WHERE swarm_id = %L', sw1));
    UPDATE worker_instances SET phase = 'retired' WHERE instance_id = wi1;
    PERFORM pg_temp.assert_fails('worker retired -> working', format('UPDATE worker_instances SET phase = ''working'' WHERE instance_id = %L', wi1));
    UPDATE worker_swarms SET state = 'disposed' WHERE swarm_id = sw1;
    PERFORM pg_temp.assert_fails('worker insert into disposed swarm (L8)', format('INSERT INTO worker_instances (instance_id, swarm_id) VALUES (%L, %L)', wi2, sw1));

    -- Spells & all 8 append-only tables (UPDATE + DELETE + TRUNCATE)
    PERFORM pg_temp.assert_fails('spell_casts silent_fallback delivered',
        format('INSERT INTO spell_casts (cast_id, room, spell_id, honesty, phase, bounces, target_digest) VALUES (%L,''kintsu'',''locust'',''silent_fallback'',''delivered'',0,%L)', sc1, repeat('a', 64)));
    INSERT INTO spell_casts (cast_id, room, spell_id, honesty, phase, bounces, target_digest)
    VALUES (sc1, 'kintsu', 'locust', 'primary', 'delivered', 0, repeat('a', 64));
    INSERT INTO spell_eval_runs (eval_id, spell_id, verdict, scorecard) VALUES (se1, 'locust', 'allow', '{}'::jsonb);
    INSERT INTO spirit_texts (room, doc_kind, body, sha256) VALUES ('kintsu', 'identity', 'hi', repeat('a', 64));
    INSERT INTO memory_amendments (memory_id, changed) VALUES (m2, 'clarified');
    INSERT INTO orihon_units (room, unit_seq, body, sha256) VALUES ('kintsu', 0, 'hello', repeat('a', 64));
    INSERT INTO orihon_nodes (room, level, start_seq, end_seq, summary, sha256) VALUES ('kintsu', 0, 0, 0, 'sum', repeat('a', 64));
    INSERT INTO insula_transitions (machine, subject_id, from_state, event_name, to_state) VALUES ('m', 's', 'a', 'e', 'b');

    FOR rev_count IN 1..1 LOOP
        PERFORM pg_temp.assert_fails('spirit_texts UPDATE', 'UPDATE spirit_texts SET body = ''x''');
        PERFORM pg_temp.assert_fails('spirit_texts DELETE', 'DELETE FROM spirit_texts');
        PERFORM pg_temp.assert_fails('spirit_texts TRUNCATE', 'TRUNCATE spirit_texts');
        PERFORM pg_temp.assert_fails('memory_amendments UPDATE', 'UPDATE memory_amendments SET changed = ''x''');
        PERFORM pg_temp.assert_fails('memory_amendments DELETE', 'DELETE FROM memory_amendments');
        PERFORM pg_temp.assert_fails('memory_amendments TRUNCATE', 'TRUNCATE memory_amendments');
        PERFORM pg_temp.assert_fails('giga_reviews UPDATE', 'UPDATE giga_reviews SET note = ''x''');
        PERFORM pg_temp.assert_fails('giga_reviews DELETE', 'DELETE FROM giga_reviews');
        PERFORM pg_temp.assert_fails('giga_reviews TRUNCATE', 'TRUNCATE giga_reviews');
        PERFORM pg_temp.assert_fails('spell_casts UPDATE', 'UPDATE spell_casts SET bounces = 9');
        PERFORM pg_temp.assert_fails('spell_casts DELETE', 'DELETE FROM spell_casts');
        PERFORM pg_temp.assert_fails('spell_casts TRUNCATE', 'TRUNCATE spell_casts');
        PERFORM pg_temp.assert_fails('spell_eval_runs UPDATE', 'UPDATE spell_eval_runs SET verdict = ''block''');
        PERFORM pg_temp.assert_fails('spell_eval_runs DELETE', 'DELETE FROM spell_eval_runs');
        PERFORM pg_temp.assert_fails('spell_eval_runs TRUNCATE', 'TRUNCATE spell_eval_runs');
        PERFORM pg_temp.assert_fails('orihon_units UPDATE', 'UPDATE orihon_units SET body = ''x''');
        PERFORM pg_temp.assert_fails('orihon_units DELETE', 'DELETE FROM orihon_units');
        PERFORM pg_temp.assert_fails('orihon_units TRUNCATE', 'TRUNCATE orihon_units');
        PERFORM pg_temp.assert_fails('orihon_nodes UPDATE', 'UPDATE orihon_nodes SET summary = ''x''');
        PERFORM pg_temp.assert_fails('orihon_nodes DELETE', 'DELETE FROM orihon_nodes');
        PERFORM pg_temp.assert_fails('orihon_nodes TRUNCATE', 'TRUNCATE orihon_nodes');
        PERFORM pg_temp.assert_fails('insula_transitions UPDATE', 'UPDATE insula_transitions SET to_state = ''x''');
        PERFORM pg_temp.assert_fails('insula_transitions DELETE', 'DELETE FROM insula_transitions');
        PERFORM pg_temp.assert_fails('insula_transitions TRUNCATE', 'TRUNCATE insula_transitions');
    END LOOP;
END;
$$;
SQL

# Automated Rust-EDGES vs SQL-trigger parity matrix check!
python3 - << 'PY'
import re
from pathlib import Path

def extract_pairs(rs_path: str, enum_name: str, edges_const: str):
    src = Path(rs_path).read_text()
    # Extract NAMES for enum_name
    m_impl = re.search(rf"impl StateAtom for {enum_name}\s*\{{.*?const NAMES[^=]*=\s*&\[(.*?)\];", src, re.S)
    names = dict(re.findall(r"Self::(\w+)\s*,\s*\"([a-z0-9_]+)\"", m_impl.group(1)))
    m_edges = re.search(rf"pub const {edges_const}[^=]*=\s*(?:\{{.*?)?&\[(.*?)\]\s*;?", src, re.S)
    edges = set()
    for frm, to in re.findall(r"\(\s*(?:\w+::)?(\w+)\s*,\s*[^,]+,\s*(?:\w+::)?(\w+)\s*\)", m_edges.group(1)):
        if frm in names and to in names:
            edges.add((names[frm], names[to]))
    return list(names.values()), edges

# Parse SQL trigger functions and verify EVERY (from, to) pair in Rust matches SQL!
sql_src = Path("substrate/schema_v1.sql").read_text()
specs = [
    ("crates/hearth/src/machines/hallway_knock.rs", "HallwayKnockStatus", "EDGES", "athanor_guard_hallway_knock", "status"),
    ("crates/hearth/src/machines/keeper_and_crane.rs", "CraneOutboxState", "CRANE_EDGES", "athanor_guard_crane_outbox", "state"),
    ("crates/hearth/src/machines/giga.rs", "GigaQueueState", "QUEUE_EDGES", "athanor_guard_giga_queue", "queue_state"),
    ("crates/hearth/src/machines/giga.rs", "GigaReviewState", "REVIEW_EDGES", "athanor_guard_giga_review", "review_state"),
    ("crates/hearth/src/machines/docket.rs", "GoalStatus", "GOAL_EDGES", "athanor_guard_docket_goal", "status"),
    ("crates/hearth/src/machines/docket.rs", "QuestState", "QUEST_EDGES", "athanor_guard_docket_quest", "state"),
    ("crates/hearth/src/machines/restart.rs", "RestartState", "EDGES", "athanor_guard_restart_intent", "state"),
    ("crates/hearth/src/machines/worker_lifecycle.rs", "SwarmState", "SWARM_EDGES", "athanor_guard_worker_swarm", "state"),
    ("crates/hearth/src/machines/worker_lifecycle.rs", "InstancePhase", "INSTANCE_EDGES", "athanor_guard_worker_instance", "phase"),
]

for rs_path, enum_name, edges_const, fn_name, col in specs:
    states, rust_edges = extract_pairs(rs_path, enum_name, edges_const)
    fn_m = re.search(rf"CREATE OR REPLACE FUNCTION {fn_name}\(\).*?\$\$(.*?)\$\$;", sql_src, re.S)
    assert fn_m, f"missing SQL function {fn_name}"
    body = fn_m.group(1)
    sql_edges = set()
    for m in re.finditer(rf"OLD\.{col}\s*=\s*'([a-z0-9_]+)'\s+AND\s+NEW\.{col}\s*=\s*'([a-z0-9_]+)'", body):
        sql_edges.add((m.group(1), m.group(2)))
    for m in re.finditer(rf"OLD\.{col}\s*=\s*'([a-z0-9_]+)'\s+AND\s+NEW\.{col}\s+IN\s*\(([^)]+)\)", body):
        frm = m.group(1)
        for to in re.findall(r"'([a-z0-9_]+)'", m.group(2)):
            sql_edges.add((frm, to))
    assert rust_edges == sql_edges, f"PARITY MISMATCH {fn_name}: rust={sorted(rust_edges)} sql={sorted(sql_edges)}"
print(f"RUST_EDGES_SQL_TRIGGER_PARITY_OK ({len(specs)}/9 machines exact match)")
PY

echo "ALL_22_TABLES_REAL_POSTGRES_VERIFIED"
