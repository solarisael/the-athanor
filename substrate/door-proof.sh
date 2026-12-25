#!/usr/bin/env bash
# Invoked only inside sandbox-house.sh --exec. No credentials on argv or in test output.
set -euo pipefail
work=${SANDBOX_DIR:?}
export ATHANOR_URL=${SANDBOX_URL:?} ATHANOR_TOKEN=${SANDBOX_TOKEN:?}
export ATHANOR_ROOM=study ATHANOR_OPERATOR=reader
unset DATABASE_URL NATS_URL SANDBOX_PG_URL SANDBOX_NATS_URL
export PULSE_ROOMS=study,garden PULSE_ASSETS=pulse PULSE_PORT=0
mkfifo "$work/listen"
"$CARGO_TARGET_DIR/debug/pulse-proxy" >"$work/listen" 2>"$work/proxy.log" &
proxy=$!
cleanup() {
    kill "$proxy" 2>/dev/null || true
    wait "$proxy" || true
}
trap cleanup EXIT
exec 5<"$work/listen"
IFS= read -rt 10 ready <&5
[[ $ready =~ ^PULSE_LISTEN=(127\.0\.0\.1:[0-9]+)$ ]]
export SANDBOX_PROXY_URL=http://${BASH_REMATCH[1]}

# Do not forward even failing test logs until checked for the actual credential.
status=0
{
    "$proxy_test" &&
    bun --no-env-file test --isolate --timeout 15000 ./adapters/core/tests ./adapters/house-mcp/tests \
        ./adapters/antigravity/tests ./adapters/omp/tests ./pulse/tests
} >"$work/tests.log" 2>&1 || status=$?
cleanup
trap - EXIT
cat <&5 >>"$work/proxy.log"
if grep -Fq -f <(printf '%s\n' "$SANDBOX_TOKEN") "$work/proxy.log" "$work/tests.log"; then
    echo 'credential in proxy or door diagnostics' >&2
    exit 1
fi
cat "$work/proxy.log" "$work/tests.log"
exit "$status"
