#!/usr/bin/env bash
# Run from the workspace root. No installed House services or credentials required.
set -euo pipefail
shopt -s nullglob
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-/tmp/athanor-clean-target-m2}"
work=$(mktemp -d /tmp/athanor-organs.XXXXXX)
cleanup() {
    if [[ -n ${nats_pid:-} ]]; then
        kill "$nats_pid" 2>/dev/null || true
        wait "$nats_pid" || true
    fi
    if [[ -n ${drain_pid:-} ]]; then
        wait "$drain_pid" || true
    fi
    pg_ctl -D "$work/pg" -m immediate stop >/dev/null 2>&1 || true
    rm -rf "$work"
}
trap cleanup EXIT

unset PGSERVICE PGSERVICEFILE PGHOSTADDR PGOPTIONS PGPASSWORD PGPASSFILE
unset PGSSLMODE PGREQUIRESSL PGCLIENTENCODING PG_BIN_DIR
export PGHOST="$work" PGPORT=55432 PGUSER=postgres PGDATABASE=postgres
initdb -D "$work/pg" -U postgres --auth=trust --no-locale --encoding=UTF8 >/dev/null
pg_ctl -D "$work/pg" -o "-k $work -h '' -p 55432" -l "$work/pg.log" start >/dev/null
export DATABASE_URL="postgresql://postgres@localhost:55432/postgres?host=$work"
# SQLx tests create isolated databases. Also prove all additive installs coexist
# and can be repeated on the same database without changing the frozen baseline.
psql -Xq -v ON_ERROR_STOP=1 "$DATABASE_URL" -f substrate/schema_v1.sql
psql -Xq -v ON_ERROR_STOP=1 "$DATABASE_URL" <<'SQL'
CREATE SCHEMA proof;
CREATE TABLE proof.v1_tables AS
    SELECT oid AS id FROM pg_class WHERE relnamespace='public'::regnamespace AND relkind='r';
CREATE VIEW proof.current_guards AS
    SELECT t.tgrelid::regclass::text AS relation, pg_get_triggerdef(t.oid) AS definition,
           pg_get_functiondef(t.tgfoid) AS implementation
    FROM pg_trigger t JOIN proof.v1_tables v ON t.tgrelid=v.id
    WHERE NOT t.tgisinternal AND t.tgenabled='O'
    UNION ALL
    SELECT c.conrelid::regclass::text, pg_get_constraintdef(c.oid), NULL
    FROM pg_constraint c JOIN proof.v1_tables v ON c.conrelid=v.id
    WHERE c.convalidated;
CREATE TABLE proof.baseline AS TABLE proof.current_guards;
SQL
for pass in 1 2; do
    for extension in crates/*/sql/install.sql; do
        PGOPTIONS='-c client_min_messages=warning' psql -Xq -1 -v ON_ERROR_STOP=1 "$DATABASE_URL" -f "$extension"
    done
    echo "Organ install pass $pass OK"
done
python3 substrate/verify_installed.py

# Let the OS allocate a loopback port. Only hand the test process the URL
# after this exact child has reported readiness.
mkfifo "$work/startup"
nats-server -js -sd "$work/jetstream" -a 127.0.0.1 -p -1 >"$work/startup" 2>&1 &
nats_pid=$!
exec 3<"$work/startup"
NATS_URL=
while IFS= read -rt 10 line <&3; do
    echo "$line" >>"$work/nats.log"
    if [[ $line =~ Listening\ for\ client\ connections\ on\ (127\.0\.0\.1:[0-9]+) ]]; then
        NATS_URL="nats://${BASH_REMATCH[1]}"
    fi
    if [[ $line == *'Server is ready'* ]]; then
        break
    fi
done
if [[ ${line:-} != *'Server is ready'* || -z $NATS_URL ]]; then
    cat "$work/nats.log" >&2
    exit 1
fi
cat <&3 >>"$work/nats.log" &
drain_pid=$!
exec 3<&-
export NATS_URL
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
bun scripts/guardrails.mjs
