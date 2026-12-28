#!/usr/bin/env bash
# Invoked by door-proof.sh with a disposable Host and a private HOME.
set -euo pipefail
export PATH="${CARGO_TARGET_DIR:?}/debug:$PATH"
export OMP_GATE="$PWD/adapters/omp/gate.ts"
repo=${SANDBOX_DIR:?}/gate-repo
log=$SANDBOX_DIR/gate-result
unset ATHANOR_GATE_BYPASS GIT_DIR GIT_INDEX_FILE GIT_WORK_TREE
git init -q "$repo"
cd "$repo"
git config user.email gate@example.invalid
git config user.name Gate
printf 'evidence/\n' >.gitignore
printf 'const n = 0;\n' >logic.ts
git add .
git commit -qm baseline
athanor gate install-hook
env -u ATHANOR_TOKEN athanor gate status --worktree 2>&1 | grep -F 'Clean tree; past proof receipts unavailable'

reject() {
    local expected=$1; shift
    if "$@" >"$log" 2>&1; then
        echo "expected refusal: $*" >&2
        exit 1
    fi
    grep -Fq -- "$expected" "$log" || { cat "$log"; exit 1; }
}

omp() {
    EXPECT_CARD=${1-} bun --no-env-file -e '
        const {registerGate} = await import(process.env.OMP_GATE);
        const handlers = new Map();
        registerGate({on: (name, handler) => handlers.set(name, handler)});
        const call = handlers.get("tool_call");
        const result = await call({toolName:"bash", input:{command:"git commit -m proof"}}, {cwd:process.cwd()});
        const card = process.env.EXPECT_CARD;
        if (card ? !result?.block || !result.reason.includes(card) : result !== undefined) {
            throw Error(`OMP: ${JSON.stringify(result)}; expected: ${card}`);
        }
    '
}

# A fourth attempt still fails, even without a contract or a reachable Host.
for i in {1..16}; do echo "if (n === $i) console.log(n);"; done | {
    echo 'function bad(n: number) {'; cat; echo '}'
} >bad.ts
git add bad.ts
for i in {1..3}; do reject 'structure(#179) ✗' athanor gate check --staged; done
reject 'structure(#179) ✗' git commit -qm invalid
rm bad.ts
git add -A
athanor gate check --staged
reject 'proof command failed' athanor gate run --kind tests -- grep -q 'n = 1' logic.ts

cat >.athanor-proof.toml <<'TOML'
[[surfaces]]
name = "logic"
paths = ["**/*.ts"]
require = ["tests"]
[[surfaces]]
name = "web"
paths = ["**/*.css", "**/*.astro"]
require = ["ui"]
artifact_paths = ["evidence/ui.png"]
[verifier]
min_files = 3
core_paths = ["core/**"]
TOML
printf 'const n = 1;\n' >logic.ts
git add .
reject 'tests ✗' athanor gate check --staged
card=$(head -1 "$log")
reject "$card" git commit -qm missing
omp "$card"
index=$(git hash-object .git/index)
athanor gate run --kind tests -- grep -q 'n = 1' logic.ts | jq -e '.red_to_green and .verdict == "pass"'
athanor gate status --worktree | grep -F 'tests ✓ (red→green)'
[[ $(git hash-object .git/index) == "$index" ]]
athanor gate check --staged
omp
printf ' ' >>logic.ts
reject 'tests ✗' athanor gate check --worktree
athanor gate check --staged
git add logic.ts
reject 'tests ✗' git commit -qm stale
reject 'tree changed during proof' athanor gate run --kind tests -- sh -c 'printf " " >>logic.ts'
git add logic.ts
athanor gate run --kind tests -- grep -q 'n = 1' logic.ts >/dev/null
# A login shell and Git hook need neither exported value. Never use the operator's config.
export HOME="$SANDBOX_DIR/gate-home"
mkdir -p "$HOME/.config/athanor" "$repo/evidence/config/athanor"
printf 'ATHANOR_URL=%s\nATHANOR_TOKEN="%s"\n' "$ATHANOR_URL" "$ATHANOR_TOKEN" >"$HOME/.config/athanor/house.env"
chmod 600 "$HOME/.config/athanor/house.env"
env -u ATHANOR_URL -u ATHANOR_TOKEN -u XDG_CONFIG_HOME git commit -qm proven
cp "$HOME/.config/athanor/house.env" evidence/config/athanor/house.env
rm "$HOME/.config/athanor/house.env"
(
    export XDG_CONFIG_HOME="$repo/evidence/config"
    env -u ATHANOR_URL -u ATHANOR_TOKEN athanor gate check --tree HEAD
    printf 'ATHANOR_URL=http://127.0.0.1:1\nATHANOR_TOKEN=bad\n' >evidence/config/athanor/house.env
    athanor gate check --tree HEAD
)
athanor gate check --tree HEAD

mkdir -p evidence
for file in style.css page.astro; do
    echo '/* change */' >"$file"
    git add "$file"
    athanor gate record --kind tests --verdict pass --command 'tsc --noEmit' >/dev/null
    reject 'ui ✗' athanor gate check --staged
    athanor gate record --kind ui --surface web --verdict pass --artifact evidence/ui.png >/dev/null
    reject 'ui ✗' athanor gate check --staged
    printf 'artifact existence probe' >evidence/ui.png
    athanor gate check --staged
    rm evidence/ui.png
    reject 'ui ✗' athanor gate check --staged
done
mkdir core
touch core/a
git add core/a
reject 'verifier ✗' athanor gate check --staged
ATHANOR_GATE_BYPASS=1 athanor gate check --staged 2>&1 | grep -F 'WARNING:'
cat >>.athanor-proof.toml <<'TOML'
[mutation]
required = true
command = ["missing-mutant-executable", "--in-diff", "{diff}"]
TOML
reject 'cannot execute proof command' athanor gate run --kind mutation
reject 'mutation ✗' athanor gate check --worktree
sed -i 's/"missing-mutant-executable", "--in-diff"/"grep", "-q", "style.css"/' .athanor-proof.toml
athanor gate run --kind mutation | jq -e '.verdict == "pass"'
reject 'mutation ✓' athanor gate check --worktree
echo "Gate ($SANDBOX_MODE): tree, structure, OMP, hook, red→green, artifacts and mutation passed"
