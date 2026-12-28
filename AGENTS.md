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

## Lesson queries

Use the live [House lessons](docs/LESSONS.md). At session start, read the project index and map. If the Host has no project selection, use `/magus the-athanor` or query `lessons` with `family: project` and `project: the-athanor`.

Identify the current step: `start`, `plan`, `build`, `prove` or `ship`. Read the relevant cards before acting. Use `stage` to narrow a manual query and follow `more` until the page set is complete. Give workers the applicable bodies, not bare IDs. Do not keep a local ID manifest.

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
