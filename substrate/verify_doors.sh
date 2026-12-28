#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
unset HTTP_PROXY HTTPS_PROXY ALL_PROXY http_proxy https_proxy all_proxy
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-/tmp/athanor-m4-target}

bun install --frozen-lockfile --ignore-scripts
bun run typecheck
bun --no-env-file substrate/door-boundaries.ts
cargo build --locked --quiet --bin pulse-proxy --bin athanor
# Build outside the House. Run inside it with the sandbox's private HOME.
proxy_test=$(cargo test --locked --no-run -p pulse-proxy --test proxy --message-format=json |
    jq -er 'select(.reason=="compiler-artifact" and .target.name=="proxy" and .executable) | .executable')
[[ -x $proxy_test ]]
export proxy_test

for mode in vault postgres; do
    scripts/sandbox-house.sh --mode "$mode" --dir "${TMPDIR:-/tmp}" --exec 'exec bash substrate/door-proof.sh'
    echo "Doors ($mode): live proof passed"
done
