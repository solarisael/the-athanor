#!/usr/bin/env bash
# Keep setup separate from the env-empty runtime: neither phase can reach a user manager.
set -euo pipefail
umask 077
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
work=$(mktemp -d /tmp/athanor-install.XXXXXXXX)
scenario=
cleanup() {
    trap - EXIT INT TERM
    if [[ $scenario ]]; then
        kill -TERM -- "-$scenario" 2>/dev/null || true
        wait "$scenario" 2>/dev/null || true
    fi
    rm -rf -- "$work"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
mkdir "$work"/{home,empty,bin,tmp}

# Only the toolchain/cache and an explicit build target cross the build boundary.
target=$(realpath -m -- "${CARGO_TARGET_DIR:-$work/target}")
case "$target/" in
    */.local/state/athanor/*|*/Projects/the-athanor/*) echo 'Unsafe build target' >&2; exit 2 ;;
esac
clean=(env -i "HOME=$work/home" "PATH=$PATH" "TMPDIR=$work/tmp" LC_ALL=C
    "XDG_CONFIG_HOME=$work/home/.config" "XDG_DATA_HOME=$work/home/.local/share"
    "XDG_STATE_HOME=$work/home/.local/state" "XDG_CACHE_HOME=$work/home/.cache"
    "XDG_RUNTIME_DIR=$work/empty" "DBUS_SESSION_BUS_ADDRESS=unix:path=$work/empty/bus")
build=("${clean[@]}" "CARGO_HOME=${CARGO_HOME:-$HOME/.cargo}" "RUSTUP_HOME=${RUSTUP_HOME:-$HOME/.rustup}"
    "CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-8}" "CARGO_TARGET_DIR=$target" "BUN_INSTALL_CACHE_DIR=${BUN_INSTALL_CACHE_DIR:-$HOME/.bun/install/cache}")

# Freeze the actual prior surfaces, not the new crates or the new verifier itself.
locked=1ad5c999a500bdd14994c81509d1ba6de573eba4
mapfile -t frozen < <(git ls-tree -d --name-only "$locked:crates")
[[ ${#frozen[@]} == 26 ]]
mapfile -t gates < <(git ls-tree --name-only -r "$locked" substrate | grep -E '^substrate/verify_.*\.sh$')
git diff --exit-code --quiet "$locked" -- "${frozen[@]/#/crates/}" adapters pulse substrate/schema_v1.sql \
    scripts/decision-points.mjs scripts/guardrails.mjs "${gates[@]}"

programs=(athanor athanor-host pulse-proxy athanor-import)
args=()
for program in "${programs[@]}"; do args+=(--bin "$program"); done
"${build[@]}" cargo build --quiet --locked "${args[@]}"
for program in "${programs[@]}"; do
    strip -o "$work/bin/$program" "$target/debug/$program"
done

# Resolve the SDK outside immutable release directories. No postinstall scripts.
cp package.json bun.lock substrate/keeper-child.ts "$work/"
"${build[@]}" bun install --cwd "$work" --frozen-lockfile --ignore-scripts --silent
"${build[@]}" "$work/node_modules/.bin/tsc" --strict --noEmit --skipLibCheck --target es2023 \
    --module preserve --allowImportingTsExtensions --types bun --typeRoots "$work/node_modules/@types" "$work/keeper-child.ts"

setsid "${clean[@]}" python3 substrate/install-proof.py "$work" &
scenario=$!
wait "$scenario"
scenario=
