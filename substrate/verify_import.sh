#!/usr/bin/env bash
# No URL or user-selected source: both databases live in this one disposable cluster.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
unset HTTP_PROXY HTTPS_PROXY ALL_PROXY http_proxy https_proxy all_proxy
exec scripts/sandbox-house.sh --mode postgres --rehearse-import \
    --exec 'exec bun --no-env-file substrate/import/host.ts'
