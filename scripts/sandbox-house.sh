#!/usr/bin/env bash
# An isolated, disposable House. --dir selects a parent, never a tree to erase.
set -euo pipefail
shopt -s nullglob
umask 077
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

die() { printf 'sandbox-house: %s\n' "$*" >&2; exit 2; }
usage() {
    echo 'usage: scripts/sandbox-house.sh --mode postgres|vault [--dir PARENT] [--rehearse-import] [--embed-proof] [--smoke | --exec COMMAND]'
}

mode= parent=/tmp action=serve command= rehearse= embed_proof= embed_pid=
while (( $# )); do
    case $1 in
        --mode) mode=${2:?missing mode}; shift 2 ;;
        --rehearse-import) rehearse=yes; shift ;;
        --embed-proof) embed_proof=yes; shift ;;
        --dir) parent=${2:?missing directory}; shift 2 ;;
        --exec|--smoke)
            [[ $action == serve ]] || die 'choose only one of --exec or --smoke'
            action=${1#--}; shift
            if [[ $action == exec ]]; then command=${1:?missing command}; shift; fi ;;
        -h|--help) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
done
[[ $mode == postgres || $mode == vault ]] || die '--mode must be postgres or vault'
[[ ! $rehearse || $mode == postgres ]] || die 'import rehearsal requires postgres'

# Check both the spelling and the resolved location, including symlinked parents.
refuse_live() {
    local candidate=$1 protected root
    for root in "$HOME/.local/state/athanor" "$HOME/Projects/the-athanor" \
        /home/solarisael/.local/state/athanor /home/solarisael/Projects/the-athanor; do
        for protected in "$root" "$(realpath -m -- "$root")"; do
            case $candidate/ in "$protected/"*) die 'refusing a live House path' ;; esac
        done
    done
}
lexical=$(realpath -ms -- "$parent")
refuse_live "$lexical"
parent=$(realpath -m -- "$parent")
refuse_live "$parent"
for variable in ${!PG@} ${!ATHANOR_@} ${!NATS_@} ${!SANDBOX_@}; do unset "$variable"; done
unset DATABASE_URL PSQLRC
mkdir -p -- "$parent"
work=$(mktemp -d -- "$parent/athanor-sandbox.XXXXXXXX")
pg_socket= host_pid= nats_pid= scenario_pid= drain_pid=
cleanup() {
    trap - EXIT INT TERM
    if [[ -n $scenario_pid ]]; then
        kill -TERM -- "-$scenario_pid" 2>/dev/null || true
        wait "$scenario_pid" 2>/dev/null || true
    fi
    if [[ -n $host_pid ]]; then
        kill -TERM "$host_pid" 2>/dev/null || true
        wait "$host_pid" 2>/dev/null || true
    fi
    if [[ -n $embed_pid ]]; then
        kill -TERM "$embed_pid" 2>/dev/null || true
        wait "$embed_pid" 2>/dev/null || true
    fi
    if [[ -n $nats_pid ]]; then
        kill -TERM "$nats_pid" 2>/dev/null || true
        wait "$nats_pid" 2>/dev/null || true
    fi
    if [[ -n $drain_pid ]]; then wait "$drain_pid" || true; fi
    if [[ -n $pg_socket ]]; then
        if [[ -f $work/pg/postmaster.pid ]]; then
            pg_ctl -D "$work/pg" -m immediate stop >/dev/null || die 'could not stop sandbox PostgreSQL'
        fi
        rmdir -- "$pg_socket"
    fi
    rm -rf -- "$work"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# A private native build by default; CI can supply its own shared ext4 target.
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$work/target}
refuse_live "$(realpath -m -- "$CARGO_TARGET_DIR")"
cargo build --locked --quiet -p host --bin athanor-host
if [[ $rehearse ]]; then
    cargo build --locked --quiet --bin athanor-import
fi
binary=$(realpath -- "$CARGO_TARGET_DIR/debug/athanor-host")
export SANDBOX_DIR=$work SANDBOX_PG_URL='' SANDBOX_NATS_URL='' SANDBOX_MODE=$mode
export HOME=$work/home ATHANOR_HOME=$work/home ATHANOR_STATE_DIR=$work/state
export XDG_STATE_HOME=$work/state XDG_CONFIG_HOME=$work/config XDG_CACHE_HOME=$work/cache
mkdir -p "$HOME" "$ATHANOR_STATE_DIR" "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME"
SANDBOX_TOKEN=$(openssl rand -hex 32)
export SANDBOX_TOKEN

start_pg() {
    # Keep socket paths short even when the sandbox parent is deeply nested.
    pg_socket=$(mktemp -d /tmp/athanor-socket.XXXXXXXX)
    initdb -D "$work/pg" -U postgres --auth=trust --no-locale --encoding=UTF8 >/dev/null
    pg_ctl -D "$work/pg" -o "-k $pg_socket -h '' -p 55432" -l "$work/pg.log" start >/dev/null
    SANDBOX_PG_URL="postgresql://postgres@localhost:55432/postgres?host=$pg_socket"
    local db=(psql -Xq -v ON_ERROR_STOP=1 "$SANDBOX_PG_URL") extension
    "${db[@]}" -f substrate/schema_v1.sql >/dev/null
    if [[ $rehearse ]]; then
        "${db[@]}" -f substrate/import/baseline.sql
    fi
    for extension in crates/*/sql/install.sql; do
        PGOPTIONS='-c client_min_messages=warning' "${db[@]}" -1 -f "$extension" >/dev/null
    done
    if [[ $rehearse ]]; then
        bash substrate/import/rehearse.sh
        return
    fi

    "${db[@]}" <<'SQL'
INSERT INTO operators(operator_key,display_name) VALUES ('reader','Sandbox Reader');
INSERT INTO spirits(room,spirit_name,operator_key) VALUES ('study','Study','reader'), ('garden','Garden','reader');
SQL
}

start_nats() {
    local server line port= password
    server=$(command -v nats-server || true)
    if [[ -z $server ]]; then
        local candidates=(/nix/store/*nats-server*/bin/nats-server)
        server=${candidates[0]:-}
    fi
    [[ -x $server ]] || die 'nats-server is required for postgres mode'
    password=$(openssl rand -hex 24)
    printf 'authorization { user: sandbox, password: "%s" }\n' "$password" >"$work/nats.conf"
    mkfifo "$work/nats-output"
    "$server" -c "$work/nats.conf" -js -sd "$work/jetstream" -a 127.0.0.1 -p -1 >"$work/nats-output" 2>&1 &
    nats_pid=$!
    exec 3<"$work/nats-output"
    while IFS= read -rt 10 line <&3; do
        echo "$line" >>"$work/nats.log"
        if [[ $line =~ Listening\ for\ client\ connections\ on\ 127\.0\.0\.1:([0-9]+) ]]; then
            port=${BASH_REMATCH[1]}
        fi
        if [[ $line == *'Server is ready'* ]]; then break; fi
    done
    [[ ${line:-} == *'Server is ready'* && -n $port ]] || die 'JetStream startup failed'
    cat <&3 >>"$work/nats.log" &
    drain_pid=$!
    exec 3<&-
    SANDBOX_NATS_URL="nats://sandbox:$password@127.0.0.1:$port"
}

args=(--mode "$mode" --bind 127.0.0.1:0)
if [[ $mode == postgres ]]; then
    start_pg
    start_nats
    export DATABASE_URL=$SANDBOX_PG_URL NATS_URL=$SANDBOX_NATS_URL
else
    mkdir -p "$work/vault/"{study,garden}
    printf '# Lighthouse\n\nThe lighthouse guides boats through the fog.\n' >"$work/vault/study/guide.md"
    printf '{"title":"Lighthouse log","weather":"fog"}\n' >"$work/vault/study/log.json"
    printf '# Garden\n\nSeedlings and flowers.\n' >"$work/vault/garden/flowers.md"
    args+=(--vault-dir "$work/vault" --room study --room garden)
fi

if [[ $embed_proof ]]; then
    mkfifo "$work/embed-port"
    bun --no-env-file substrate/embed-proof.mjs "$work/embed-log" >"$work/embed-port" &
    embed_pid=$!
    IFS= read -rt 10 port <"$work/embed-port" || die 'embedding fixture did not start'
    [[ $port =~ ^[0-9]+$ ]] || die 'invalid embedding fixture port'
    export ATHANOR_EMBED_URL="http://127.0.0.1:$port/api/embed" ATHANOR_EMBED_MODEL=sandbox:fixture
    export ATHANOR_EMBED_DIMENSIONS=3 ATHANOR_EMBED_TIMEOUT_SECS=2
fi

mkfifo "$work/host-output"
ATHANOR_TOKEN=$SANDBOX_TOKEN "$binary" "${args[@]}" >"$work/host-output" &
host_pid=$!
exec 4<"$work/host-output"
IFS= read -rt 30 ready <&4 || die 'Host did not start'
[[ $ready =~ ^ATHANOR_LISTEN=(127\.0\.0\.1:[0-9]+)$ ]] || die 'unexpected listener address'
export SANDBOX_URL="http://${BASH_REMATCH[1]}"
if [[ $action == serve ]]; then
    for name in SANDBOX_URL SANDBOX_TOKEN SANDBOX_PG_URL SANDBOX_NATS_URL SANDBOX_DIR; do
        printf '%s=%q\n' "$name" "${!name}"
    done
fi
case $action in
    smoke) curl --noproxy '*' --max-time 10 -fsS "$SANDBOX_URL/health"; echo ;;
    exec)
        setsid bash -c "$command" 4<&- &
        scenario_pid=$!
        wait "$scenario_pid" ;;
    serve) wait "$host_pid"; host_pid= ;;
esac
