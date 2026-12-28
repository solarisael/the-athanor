#!/usr/bin/env bash
set -euo pipefail
umask 022
export LC_ALL=C
unset CDPATH TAR_OPTIONS GZIP

die() {
    printf 'build-linux-release: %s\n' "$*" >&2
    exit 1
}

usage='Usage: build-linux-release.sh --version VERSION --out DIR [--bin-dir DIR]'
version= out= bins=
while (($#)); do
    [[ $# -ge 2 && -n $2 ]] || die "$usage"
    case $1 in
        --version) version=$2 ;;
        --out) out=$2 ;;
        --bin-dir) bins=$2 ;;
        *) die "$usage" ;;
    esac
    shift 2
done

[[ -n $version && -n $out ]] || die "$usage"
[[ $(uname -sm) == 'Linux x86_64' ]] || die 'requires Linux x86_64'

# Resolve caller-relative paths before moving to the workspace. Never build through a link.
plain_path() {
    local path
    path=$(realpath -ms -- "$1")

    [[ $(realpath -m -- "$1") == "$path" ]] || die "symlink in path: $1"
    printf '%s\n' "$path"
}

out=$(plain_path "$out")
if [[ -n $bins ]]; then
    bins=$(plain_path "$bins")
fi
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

mkdir -p -- "$out"
work=$(mktemp -d -- "$out/.athanor.XXXXXXXX")
scratch_target=
trap 'rm -rf -- "$work" ${scratch_target:+"$scratch_target"}' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
bundle=$work/bundle
mkdir -- "$bundle"

if [[ -z $bins ]]; then
    if [[ -z ${CARGO_TARGET_DIR:-} ]]; then
        scratch_target=$(mktemp -d /tmp/athanor-build.XXXXXXXX)
    fi
    target_dir=$(plain_path "${CARGO_TARGET_DIR:-$scratch_target}")
    cargo build --locked --release --target-dir "$target_dir" \
        --bin athanor --bin athanor-host --bin athanor-import --bin pulse-proxy
    bins=$(plain_path "$target_dir/release")
fi

# Only tracked runtime assets travel. Local configs, dependencies and test trees stay behind.
git ls-files -z --error-unmatch -- LICENSE NOTICE package.json bun.lock \
    pulse/index.html pulse/src adapters ':(exclude,glob)adapters/**/tests/**' \
    substrate/schema_v1.sql ':(glob)crates/*/sql/install.sql' > "$work/assets"

stage() {
    local source=$1 dest=$bundle/$2 mode=${3:-0644} before
    before=$(stat -c '%d:%i:%s:%z' -- "$source")
    [[ -f $source && ! -L $source ]] || die "expected a regular file: $source"
    [[ $(realpath -e -- "$source") == "$(realpath -ms -- "$source")" ]] || die "symlink in $source"

    install -DT -m "$mode" -- "$source" "$dest"
    cmp -- "$source" "$dest" || die "source changed while staging: $source"
    [[ $before == "$(stat -c '%d:%i:%s:%z' -- "$source")" ]] || die "source replaced: $source"
}

while IFS= read -r -d '' path; do
    stage "$path" "$path"
done < "$work/assets"
[[ -s $bundle/crates/proof-receipts/sql/install.sql ]] || die "missing proof receipt SQL"

stage installer/keeper-session.ts installer/keeper-session.ts
stage installer/install.sh install.sh 0755
for unit in athanor-host.service athanor-pulse.service; do
    stage "installer/systemd/$unit" "systemd/$unit"
done
for command in athanor athanor-host athanor-import pulse-proxy; do
    [[ -x $bins/$command ]] || die "not executable: $bins/$command"
    stage "$bins/$command" "bin/$command" 0755
done

# Verify the templates offline against the staged executable, never the user's manager.
if command -v systemd-analyze >/dev/null; then
    mkdir -p -- "$work/.local/bin"
    ln -- "$bundle/bin/athanor" "$work/.local/bin/athanor"
    env -i PATH="$PATH" HOME="$work" XDG_RUNTIME_DIR="$work" \
        systemd-analyze --user --generators=no --man=no verify "$bundle"/systemd/*.service
    rm -- "$work/.local/bin/athanor"
else
    printf 'systemd-analyze unavailable; unit syntax not checked\n' >&2
fi

# Rust checks the version before it can name a directory or archive.
"$bundle/bin/athanor" manifest build --bundle "$bundle" --version "$version" \
    --target linux-x86_64 --sums "$work/SHA256SUMS"
"$bundle/bin/athanor" manifest verify --bundle "$bundle"
name=athanor-${version#v}-linux-x86_64
archive=$name.tar.gz

for artifact in "$name" "$archive" SHA256SUMS; do
    [[ ! -e $out/$artifact && ! -L $out/$artifact ]] || die "refusing to replace $out/$artifact"
done

mv -T -- "$bundle" "$work/$name"
tar --format=gnu --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner \
    --mode='u=rwX,go=rX' -C "$work" -cf - -- "$name" | gzip -n -6 > "$work/$archive"

for artifact in "$name" "$archive" SHA256SUMS; do
    mv -nT -- "$work/$artifact" "$out/$artifact"
    [[ ! -e $work/$artifact ]] || die "output already exists: $out/$artifact"
done
printf 'Release: %s/%s\n' "$out" "$archive"
