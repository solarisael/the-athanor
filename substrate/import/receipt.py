"""Independently compute the receipt from both sandbox databases, not importer SQL."""
from collections import defaultdict
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess


work = Path(os.environ['SANDBOX_DIR'])
source = os.environ['ATHANOR_IMPORT_SOURCE_URL']
target = os.environ['SANDBOX_PG_URL']

# From extra.sql, in byte order. None marks a relation that cannot be read safely.
EXTRAS = [
    ('extra_schema.experiment', 1),
    ('extra_schema.memories', 1),
    ('extra_schema.notes', 2),
    ('extra_schema.unbuilt', None),
    ('public."Bot State; DROP TABLE memories"', 1),
    ('public.discord_messages', 3),
    ('public.gym_walk_ledger', 0),
    ('public.remote_feed', None),
]


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def query(url, sql):
    result = subprocess.run(['psql', '-XqAt', '-v', 'ON_ERROR_STOP=1', url],
                            input="SET TIME ZONE 'UTC';\n" + sql, text=True,
                            stdout=subprocess.PIPE, check=True)

    return result.stdout.splitlines()


def fingerprint(rows):
    hashes = sorted(sha256(bytes.fromhex(row)).digest() for row in rows)

    return {'count': len(hashes), 'sha256': sha256(b''.join(hashes)).hexdigest()}


def inventory(url, tables):
    result = {}

    for name in tables:
        require(all(part.isidentifier() for part in name.split('.')), 'unexpected fixture identifier')
        rows = query(url, f"SELECT encode(convert_to(to_jsonb(t)::text,'UTF8'),'hex') FROM ONLY {name} t;")
        result[name] = fingerprint(rows)

    return result


def verify_watermarks(sequences):
    owned = query(target, """
        SELECT seq.relname, rel.relname, col.attname FROM pg_class seq
        JOIN pg_depend d ON d.objid=seq.oid AND d.classid='pg_class'::regclass
        JOIN pg_class rel ON rel.oid=d.refobjid
        JOIN pg_attribute col ON col.attrelid=rel.oid AND col.attnum=d.refobjsubid
        WHERE seq.relkind='S' AND seq.relnamespace='public'::regnamespace AND d.deptype IN ('a','i');
    """)
    require('memories_id_seq' in sequences, 'missing memory sequence')
    require('worker_notebooks_entry_id_seq' in sequences, 'missing notebook sequence')

    for line in owned:
        seq, table, column = line.split('|')
        value, called, maximum = query(target, f'''
            SELECT last_value, is_called, (SELECT max("{column}") FROM "{table}") FROM "{seq}";
        ''')[0].split('|')
        actual = {'last_value': int(value), 'is_called': called == 't'}
        require(sequences.get(seq) == actual, f'wrong sequence receipt: {seq}')
        require(not maximum or int(value) + actual['is_called'] > int(maximum), f'collision: {seq}')

    return len(owned)


receipt = json.loads((work / 'receipt.json').read_text())
require(receipt == json.loads((work / 'replay.json').read_text()), 'replay changed receipt')
extras = [{'name': name, 'row_count': count} for name, count in EXTRAS]
require(receipt['ignored_extra_tables'] == extras, 'wrong extra table report')
require(receipt['embedding_model'] == os.environ['ATHANOR_IMPORT_EMBEDDING_MODEL'], 'wrong embedding model')

busy = json.loads((work / 'busy.json').read_text())
busy_extras = [{'name': name, 'row_count': 1 if name == 'public.gym_walk_ledger' else count}
               for name, count in EXTRAS]
require(busy == receipt | {'ignored_extra_tables': busy_extras}, 'replay changed more than the extra table count')

# The migrated tables, listed before the fixture added anything beside them.
legacy = (work / 'legacy_tables').read_text().split()
originals = inventory(source, [name.removeprefix('public.') for name in legacy])
imported = inventory(target, query(target, """
    SELECT tablename FROM pg_tables WHERE schemaname='public' AND tablename <> 'import_checkpoint';
"""))

for key, actual in [('source', originals), ('target', imported)]:
    recorded = receipt[key]
    mismatches = [name for name in recorded.keys() | actual.keys() if recorded.get(name) != actual.get(name)]
    require(not mismatches, f'{key} content/count mismatch: {mismatches}')

# Check the original rows themselves across the connection boundary. Each v1
# projection is separately checked against its fixture in check/*.sql.
staged = defaultdict(list)
for row in query(target, "SELECT rel, encode(convert_to(doc::text,'UTF8'),'hex') FROM import_source;"):
    rel, data = row.split('|')
    staged[rel].append(data)

require(staged.keys() <= originals.keys(), 'unknown source rows')
for rel, expected in originals.items():
    require(fingerprint(staged[rel]) == expected, f'original not preserved: {rel}')

required = '''units operators spirits spirit_texts room_settings spellbook_pages memories
akasha_embeddings akasha_commons_rooms akasha_memory_search
memory_amendments named_entities design_documents lessons lesson_trigger_events
paper_boats active_boat_paths hallway_channels hallway_messages hallway_knocks crane_outbox
giga_events giga_candidates giga_reviews docket_goals docket_quests docket_attempts restart_intents
worker_swarms worker_instances spells spell_tier_chains spell_casts spell_eval_runs orihon_units
orihon_nodes insula_transitions hallway_read_positions anamnesis anamnesis_reps memory_threads
memory_thread_members memory_thread_refs memory_thread_links memory_thread_archive'''.split()
missing = [name for name in required if not imported[name]['count']]
require(not missing, f'fixture omitted table families: {missing}')
# Legacy lifecycle notebooks remain in the archive, not in active room books.
require(imported.get('worker_notebooks') == fingerprint([]), 'missing or populated worker_notebooks')
# v0.7 has memory vectors only. Lesson vectors must be built from the installed text.
require(imported.get('lesson_embeddings') == fingerprint([]), 'missing or populated lesson_embeddings')
require(imported.get('lesson_projects') == fingerprint([]), 'legacy sessions must not pin a project')
require(imported.get('lesson_evaluation_turns') == fingerprint([]), 'legacy sessions have no turn clock')
require(imported.get('proof_receipts') == fingerprint([]), 'legacy data must not attest to Git trees')
watermarks = verify_watermarks(receipt['sequences'])
floors = {'anamnesis': 9402, 'anamnesis_reps': 9501, 'memory_threads': 9602,
          'memory_thread_members': 8222, 'memory_thread_refs': 8304}
require(receipt['source_next_ids'] == floors, 'source sequence floors differ')
for table, floor in floors.items():
    seq = receipt['sequences'][table + '_id_seq']
    require(seq['last_value'] + seq['is_called'] >= floor, f'reused legacy id: {table}')
print(f"Import: {len(originals)} source / {len(imported)} target digests, "
      f"{len(required)} populated families and {watermarks} owned sequences verified")
