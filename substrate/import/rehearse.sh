#!/usr/bin/env bash
# Internal pre-boot phase. The owning sandbox has installed v1 and every organ.
set -euo pipefail
export LC_ALL=C PGOPTIONS='-c client_min_messages=warning'
work=${SANDBOX_DIR:?}
[[ $SANDBOX_PG_URL =~ ^postgresql://postgres@localhost:55432/postgres\?host=(/tmp/athanor-socket\.[A-Za-z0-9]{8})$ ]]
[[ -S ${BASH_REMATCH[1]}/.s.PGSQL.55432 && $HOME == "$work/home" ]]
legacy=${SANDBOX_PG_URL/\/postgres\?/\/legacy?}
psql_cmd=(psql -XqAt -v ON_ERROR_STOP=1)
source_db() { "${psql_cmd[@]}" "$legacy" "$@"; }
target_db() { "${psql_cmd[@]}" "$SANDBOX_PG_URL" "$@"; }

# Pin the real migration chain, never a moving worktree or an operator database.
git archive b1d147a401bc67b049cae3ccbdf03d170d919707 substrate/migrations | tar xf - -C "$work"
target_db -c 'CREATE DATABASE legacy'
for f in "$work"/substrate/migrations/*.sql; do
    source_db -f "$f" >/dev/null
    version=${f##*/}
    source_db -c "INSERT INTO schema_migrations(version) VALUES ($((10#${version%%_*}))) ON CONFLICT DO NOTHING"
done
[[ $(source_db -c 'SELECT count(*) FROM schema_migrations WHERE version BETWEEN 1 AND 53') == 53 ]]
source_db -c "SELECT format('%I.%I',schemaname,tablename) FROM pg_tables
    WHERE schemaname NOT IN ('pg_catalog','information_schema')" >"$work/legacy_tables"
[[ $(wc -l <"$work/legacy_tables") == 88 ]]
for f in substrate/import/fixture/*.sql substrate/import/extra.sql; do source_db -1 -f "$f" >/dev/null; done
source_db <<'SQL'
CREATE ROLE legacy_reader LOGIN;
GRANT pg_read_all_data TO legacy_reader;
GRANT EXECUTE ON FUNCTION pg_catalog.pg_control_system() TO legacy_reader;
ALTER ROLE legacy_reader SET log_statement = 'all';
SQL

# Independent before/after proof includes DDL, original data and sequence state.
snapshot() { pg_dump "$legacy" | sed -E '/^\\(un)?restrict /d' | sha256sum; }
before=$(snapshot)
export ATHANOR_IMPORT_SOURCE_URL=${legacy/postgres@/legacy_reader@}
export ATHANOR_IMPORT_TARGET_URL=$SANDBOX_PG_URL
importer=$CARGO_TARGET_DIR/debug/athanor-import
refuse() {
    local expected=$1
    shift
    if "$importer" "$@" >"$work/refusal" 2>&1; then
        echo 'unexpected importer acceptance' >&2
        exit 1
    fi
    grep -Fq "$expected" "$work/refusal"
    if grep -Eq 'postgres(ql)?://|import-secret' "$work/refusal"; then
        echo 'credential in importer refusal' >&2
        exit 1
    fi
}

# Same cluster and DB under different spellings; never rely on string inequality.
ATHANOR_IMPORT_SOURCE_URL=$SANDBOX_PG_URL refuse 'same database'
ATHANOR_IMPORT_SOURCE_URL=${SANDBOX_PG_URL/postgres@/postgres:import-secret@} refuse 'same database'

# Each House table is required, whatever else shares the database.
admin=${SANDBOX_PG_URL/\/postgres\?/\/template1?}
"${psql_cmd[@]}" "$admin" -c 'CREATE DATABASE incomplete TEMPLATE legacy'
incomplete_db() { "${psql_cmd[@]}" "${legacy/\/legacy\?/\/incomplete?}" "$@"; }
refuse_incomplete() {
    ATHANOR_IMPORT_SOURCE_URL=${ATHANOR_IMPORT_SOURCE_URL/\/legacy\?/\/incomplete?} refuse "$1"
}
while IFS=. read -r schema table; do
    label=$schema.$table
    expected="missing legacy table ${label#public.};"
    # The migration ledger is checked first and has its own refusal.
    [[ $table != schema_migrations ]] || expected='cannot read legacy migration ledger'

    incomplete_db -c "ALTER TABLE $schema.$table RENAME TO absent"
    refuse_incomplete "$expected"
    incomplete_db -c "ALTER TABLE $schema.absent RENAME TO $table"
done <"$work/legacy_tables"

# A malformed scope aborts the import. It never widens a lesson or silently disarms it.
for scope in NULL "'tool:'" "'tool:Edit(**/*.ts)'" "'tool:edit([)'"; do
    incomplete_db -c "UPDATE lessons SET trigger_scope=ARRAY[$scope]::text[] WHERE lesson_key='coding' AND id=3003"
    refuse_incomplete 'invalid imported lesson'
done
incomplete_db -c 'DROP TABLE thread_event_archive'
refuse_incomplete 'missing legacy table thread_event_archive;'

target_db -c "INSERT INTO operators(operator_key,display_name) VALUES ('occupied','Not empty')"
refuse 'non-empty target table'
refuse 'non-empty target table' --idempotent
target_db -c "DELETE FROM operators WHERE operator_key='occupied'"
# A late v1 rejection must roll back the earlier identity stage, not just the last insert.
target_db -c 'ALTER TABLE memories ADD CONSTRAINT proof_failure CHECK (id <> 401)'
refuse 'SQLSTATE 23514'
[[ $(target_db -c 'SELECT count(*) FROM spirits') == 0 ]]
target_db -c 'ALTER TABLE memories DROP CONSTRAINT proof_failure'

"$importer" >"$work/receipt.json"
refuse 'non-empty target'
"$importer" --idempotent >"$work/replay.json"
# The other programs keep working. Their new rows change the report, not the verified import.
source_db -c "INSERT INTO gym_walk_ledger VALUES ('2025-09-01')"
"$importer" --idempotent >"$work/busy.json"
source_db -c 'DELETE FROM gym_walk_ledger'
# legacy_reader logs every statement: an extra table is counted and otherwise untouched.
grep -Eq 'SELECT count\(\*\) FROM ONLY public\.discord_messages$' "$work/pg.log"
if grep -F 'discord_messages' "$work/pg.log" | grep -Ev 'SELECT count\(\*\) FROM ONLY public\.discord_messages$' >&2; then
    echo 'importer read an extra table' >&2
    exit 1
fi
python3 substrate/import/receipt.py
for f in substrate/import/check/*.sql; do target_db -1 -f "$f" >/dev/null; done
[[ $(snapshot) == "$before" ]]
grep -Eiq 'SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY' "$work/pg.log"

# The frozen probe deliberately writes synthetic rows. Run it on a physical
# database clone of the imported state to keep Host startup and IDs pristine.
"${psql_cmd[@]}" "$admin" -c 'CREATE DATABASE guard_probe TEMPLATE postgres'
probe=${SANDBOX_PG_URL/\/postgres\?/\/guard_probe?}
DATABASE_URL=$probe python3 substrate/verify_installed.py
ATHANOR_IMPORT_TARGET_URL=$probe refuse 'checkpoint mismatch' --idempotent
# Same identity and row count, changed content: replay must not trust the checkpoint alone.
target_db -c "UPDATE operators SET display_name=display_name || '!' WHERE operator_key='reader'"
refuse 'checkpoint mismatch' --idempotent
target_db -c "UPDATE operators SET display_name=left(display_name,-1) WHERE operator_key='reader'"
target_db -c "SELECT nextval('memories_id_seq')" >/dev/null
refuse 'checkpoint mismatch' --idempotent
next=$(target_db -c 'SELECT max(id)+1 FROM memories')
target_db -c "ALTER SEQUENCE memories_id_seq RESTART WITH $next"
"$importer" --idempotent >"$work/replay.json"
[[ $(snapshot) == "$before" ]]
echo 'Import: 53 migrations, 88 required and 8 extra tables, read-only source, rollback, refusal, verified replay and guards passed'
