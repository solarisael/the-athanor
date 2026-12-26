# Agent rules for the-athanor

## Version discipline (Sol's standing rule)

**Agents do not change version strings. Ever.** Not in `package.json`, not in `Cargo.toml`, not in build scripts, not in docs.
Sol bumps versions himself when *he* decides a release happens.
An agent's job ends at `[Unreleased]` in `CHANGELOG.md`. Ordinary fixes and features accumulate there with no version bump.

The policy Sol follows, so that you do not propose something else:

- A version changes only when a release payload is built AND deployed.
- It moves by the smallest possible step. Prefer a sub-patch (`0.9.6` → `0.9.6.1`) over a patch bump. The installer treats versions as opaque strings, so four segments are safe.
- The minor version never moves toward `1.0` without Sol's explicit say-so.
- A follow-up never takes an `-rc` suffix. `0.9.x-rc1` sorts *before* `0.9.x` in semver and reads as a downgrade.
- "Current source version" claims in docs track the release train, not each hotfix.

## Lesson queries: execute at each stage

The `lessons/` folder holds one query file for each stage of the work.
Each line is a complete argument object for the `lessons` tool.

| File | Run it |
|---|---|
| `lessons/start.jsonl` | at the start of each session, before you read code |
| `lessons/plan.jsonl` | before the first edit or fanout |
| `lessons/build.jsonl` | before you write code |
| `lessons/prove.jsonl` | before you write a test or report work as done |
| `lessons/ship.jsonl` | before a commit, push, pull request, issue, or deploy |

1. Submit every line of the file unchanged, once per task.
2. Check each reply against the line that produced it. `more` must be `false`, and the returned IDs must be exactly the requested IDs.
3. Read every returned body before you start that stage.
4. Give workers the complete bodies of their stages, inline or through a shared packet. Bare IDs are not enough.

A reply does not name its family. The `family` in the query is the only record of it, so keep each reply with its query and cite a lesson as family plus ID.
Stop on a failure, invalid JSON, a missing or extra ID, or an incomplete body. Do not shrink the query to make it pass.
[House Lessons](docs/LESSONS.md) explains how to recover a cut page and holds the full query contract.

PostgreSQL owns the lesson bodies.
Apply each lesson when its trigger matches the task. Retrieval does not activate parked projects or authorize additional work.
Query the registry for more task-specific lessons when you need them. If a text query misses, filter by `tag` or `stage`.

## Read before implementation

Read `docs/ROADMAP.md`, `docs/ARCHITECTURE.md`, and `docs/EVIDENCE.md`.
When two documents disagree, follow the one that owns the subject, and check it against the code.

## State machine contracts

`docs/state-machines/` holds the contracts for the state machines.
Read a machine's contract before you change its transitions.
A change to its states, transition writers, or rules updates the contract in the same commit.

## Main surface

Pulse, the web client in `pulse/`, is the House's main operator surface. `crates/pulse-proxy/` serves it.

## Recording lessons

A rule that belongs to this repository is a project lesson with `project: "the-athanor"`.
That covers the runtime, substrate, delivery, Host, installer, adapters, and Pulse.
The `the-athanor-gui` project belongs to a different repository. Do not apply its lessons here or record new ones into it from here.

Record a lesson with the `remember` tool: `kind: "lesson"`, `family: "project"`, the `project` above, and a `slug`, `title`, and `body`.
A rule that would hold in any repository with the same tools is a `coding` lesson instead.
