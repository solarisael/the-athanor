#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")/.."

# The sandbox owns the listener and its children. Never reuse an inherited endpoint.
unset SANDBOX_URL SANDBOX_TOKEN SANDBOX_DIR SANDBOX_PG_URL SANDBOX_NATS_URL
unset HTTP_PROXY HTTPS_PROXY ALL_PROXY http_proxy https_proxy all_proxy
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-/tmp/athanor-m3-target}"

for mode in vault postgres; do
    scripts/sandbox-house.sh --mode "$mode" --embed-proof --exec "exec bun --no-env-file substrate/host-proof.mjs $mode"
    echo "Host ($mode): live proof passed"
done
