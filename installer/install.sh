#!/usr/bin/env bash
# Run from an authenticated release archive. A bundled verifier checks integrity, not origin.
set -euo pipefail
umask 077

die() {
    printf 'install: %s\n' "$*" >&2
    exit 1
}

mode=vault
if (($#)); then
    [[ $# == 2 && $1 == --mode && ( $2 == vault || $2 == postgres ) ]] ||
        die 'Usage: install.sh [--mode vault|postgres]'
    mode=$2
fi

[[ ${HOME:-} == /* && $HOME != / ]] || die 'set HOME to your absolute home directory'
bundle=$(dirname -- "$(realpath -ms -- "${BASH_SOURCE[0]}")")
root=$HOME/.local/share/athanor
bin=$HOME/.local/bin
cli=$bin/athanor
source_cli=$bundle/bin/athanor

for path in "$source_cli" "$root" "$cli"; do
    [[ $(realpath -m -- "$path") == "$path" ]] || die "unsafe path: $path"
done
[[ -f $source_cli && -x $source_cli ]] || die 'missing executable bin/athanor'
[[ ! -e $cli && ! -L $cli ]] || die "$cli already exists; use athanor update --root $root --bundle $bundle"

# Keep a private copy of the verifier from the authenticated archive through publication.
before=$(stat -c '%d:%i:%s:%z' -- "$source_cli")
mkdir -p -- "$bin"
tmp=$(mktemp -- "$bin/.athanor.XXXXXXXX")
trap 'rm -f -- "$tmp"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
cp -- "$source_cli" "$tmp"
cmp -- "$source_cli" "$tmp"
[[ $before == "$(stat -c '%d:%i:%s:%z' -- "$source_cli")" ]] || die 'bin/athanor changed during copy'

chmod 0700 -- "$tmp"
"$tmp" manifest verify --bundle "$bundle"
for unit in athanor-host.service athanor-pulse.service; do
    [[ -s $bundle/systemd/$unit ]] || die "missing service template: $unit"
done
"$tmp" install --bundle "$bundle" --root "$root" --mode "$mode"
"$tmp" doctor --root "$root"
cmp -- "$source_cli" "$tmp" || die 'bin/athanor changed during installation'

sync -- "$tmp"
ln -T -- "$tmp" "$cli"
sync -- "$bin"

printf 'Installed %s in %s mode. No services were installed or started.\n' "$cli" "$mode"
printf 'Optional user units: %s/systemd/. Set ATHANOR_TOKEN in ~/.config/athanor/house.env (mode 0600).\n' "$bundle"
if [[ $mode == postgres ]]; then
    printf 'Postgres mode also needs DATABASE_URL and NATS_URL in that file.\n'
fi
