# Worker

A worker instance is one bounded task run. A swarm groups instances and closes when all of them retire.
Hearth owns both machines in `crates/hearth/src/machines/worker_lifecycle.rs`.
The House records worker state. It does not start or stop a worker process.

## Instance moves

| From | Event | To |
|---|---|---|
| `reserved` | `bind_session` | `starting` |
| `reserved` | `retire` | `retired` |
| `starting` | `begin_work` | `working` |
| `starting` | `retire` | `retired` |
| `working` | `request_handoff` | `handoff_pending` |
| `working` | `settle` | `settled` |
| `working` | `budget_exhausted` | `retired` |
| `working` | `retire` | `retired` |
| `handoff_pending` | `settle` | `settled` |
| `handoff_pending` | `budget_exhausted` | `retired` |
| `handoff_pending` | `retire` | `retired` |
| `settled` | `retire` | `retired` |

A phase never moves backward. `retired` is terminal.
`settled` is not. A settled worker must still retire before its swarm can close.
`budget_exhausted` retires the worker in one move.

## Swarm moves

| From | Event | To |
|---|---|---|
| `open` | `dispose` | `disposed` |

## Rules

- `worker_step` names an instance and an event. The first `bind_session` for an unknown instance creates a swarm with that one instance.
- An instance never changes swarm. A disposed swarm accepts no new instance.
- The last retirement disposes the swarm in the same commit. A caller cannot dispose a swarm directly.
- A room can move its own workers only.

**PostgreSQL** (`crates/worker-store/src/lib.rs`) locks the swarm before it tests for the last retirement. An active spirit is necessary for each step.

**Vault** (`crates/vault/src/journal.rs`) keeps one append-only journal for each single-worker swarm.
Each step replays the journal under a room lock. An illegal, damaged or foreign journal is refused.
Retirement replaces the journal with one tombstone. A later step, including a new bind, is refused.

Worker notebooks are append-only notes in `crates/worker-store/src/notebooks.rs`. They have no lifecycle and do not change a worker phase.

Tests: `crates/worker-store/tests/retirement.rs`, `crates/vault/tests/storage.rs`, `crates/dispatch/tests/backends.rs`.
