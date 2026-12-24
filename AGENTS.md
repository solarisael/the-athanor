# Agent rules for the-athanor

## Version discipline (Sol's standing rule — HARDENED 2026-08-14)

Do NOT change version numbers on every change. Ordinary fixes and features
accumulate under `CHANGELOG.md` `[Unreleased]` with no version bump.

A version string changes only when a release payload is actually built AND
deployed, and then as the smallest possible step: prefer a sub-patch
(`0.9.6` → `0.9.6.1`) over a patch bump. Never move the minor version toward
`1.0` without Sol's explicit say-so. Never use `-rc` suffixes for follow-ups —
`0.9.x-rc1` sorts *before* `0.9.x` in semver and reads as a downgrade. The
installer treats versions as opaque strings, so four-segment sub-patches are
safe.

Doc "current source version" claims track the release train, not each hotfix.

**Agents do not change version strings. Ever.** Not in `package.json`, not in
`Cargo.toml`, not in build scripts, not in docs. Sol bumps versions himself when *he* decides a
release happens. An agent's job ends at `[Unreleased]`.

## Lesson queries — execute at each stage

The `lessons/` folder holds one query file for each stage of the work.
Each line is a complete argument object for `xd://lessons`.

| File | Read it |
|---|---|
| `lessons/start.jsonl` | at the start of each session, before you read code |
| `lessons/plan.jsonl` | before the first edit or fanout |
| `lessons/build.jsonl` | before you write code |
| `lessons/prove.jsonl` | before you write a test or report work as done |
| `lessons/ship.jsonl` | before a commit, push, pull request, issue, or deploy |

Submit every line of a file unchanged, once per task.
Check that every requested ID returns within its stated family.
Read every returned body before you start that stage.
Give workers the complete returned bodies of their stages, inline or through a shared packet.
Do not skip a batch or replace bodies with bare IDs.
Stop on failure, invalid JSON, a missing or wrong-family ID, or an incomplete body.
Recover a cut page without changing the query: [Reading and checking shell pages](docs/LESSONS.md#reading-and-checking-shell-pages).

PostgreSQL owns the lesson bodies.
Apply each lesson when its trigger matches the task.
Retrieval does not activate parked projects or authorize additional work.
Read `docs/LESSONS.md` for unavailable references and the query contract.
Read `docs/ROADMAP.md`, `docs/ARCHITECTURE.md`, and `docs/EVIDENCE.md` before implementation.
Use current owning documentation when historical notes disagree.

Query the registry for additional task-specific lessons when needed.
Use shape and technology filters when a lexical query misses relevant guidance.
Preserve the lesson family with each ID.

## State machine contracts

`docs/state-machines/` holds one contract file for each state machine.
A change to a machine's states, transition writers, or rules updates its file in the same commit.
Read the machine's file before you change its transitions.

## Main surface (standing, 2026-08-28 — project lesson 462)

The web client at `gui-prototype/` is the House's main operator surface.
The parked Godot client moved to the private `solarisael/athanor-godot` repository.
The release does not ship it. Its rules, including typography, live in that repository's `AGENTS.md`.

## Lessons scopes: runtime vs GUI

Two project scopes, deliberately separate:

- **`the-athanor`** — runtime, substrate, delivery, Host, installer, adapter
  rules. Version discipline (lesson 358) lives here. The main-surface
  direction (lesson 462) also lives here.
- **`the-athanor-gui`** — Godot client taste: theme, typography, layout, screen
  contracts. These lessons apply only inside the private `solarisael/athanor-godot`
  repository, and only when Sol reopens the Godot client.

Record new lessons into the matching scope with the `remember` organ
(`kind: project-lesson`, `project` as above).
