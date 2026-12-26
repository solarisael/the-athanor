# Restart intent

A restart intent is a PostgreSQL record that lets one process replace another.
Hearth owns the states in `crates/hearth/src/machines/restart.rs`. `crates/restart/src/` applies them.

This is not the `athanor keeper` handoff.
The keeper works in both storage modes and never reads or changes an intent. See [Keeper](minor.md#keeper).

## Moves

| From | Event | To |
|---|---|---|
| `requested` | `arm_exit` | `exiting` |
| `requested` | `fail` | `failed` |
| `requested` | `expire` | `expired` |
| `exiting` | `keeper_claim` | `claimed` |
| `exiting` | `fail` | `failed` |
| `exiting` | `expire` | `expired` |
| `claimed` | `begin_relaunch` | `relaunching` |
| `claimed` | `fail` | `failed` |
| `claimed` | `expire` | `expired` |
| `relaunching` | `verify_successor` | `verified` |
| `relaunching` | `fail` | `failed` |
| `relaunching` | `expire` | `expired` |

`verified`, `failed` and `expired` are terminal.

## Rules

- A workspace has at most one live intent. An exact replay returns its current state. A different request cannot reuse the ID.
- Request, exit, verify and keeper operations use separate capabilities. Provisioning again cannot replace a secret.
- Only the requesting process can arm or cancel. It can cancel only before a keeper claims.
- A workspace can arm three exits in one hour. The fourth is refused.
- A claim adds one to the epoch and issues a lease once. Relaunch and keeper failure must present that lease.
- An intent allows two launches. The second launch replaces the successor proof without a state move. A third attempt fails the intent.
- A keeper failure must name the current attempt. A late failure cannot cancel a newer launch.
- The successor must be a different process with the current epoch, attempt and proof. A resume keeps the session, and a fresh start changes it.
- Terminal states clear the lease and the proof.
- Each state change and each launch writes one append-only audit event.

## Deadlines

| State | Time allowed |
|---|---|
| `requested` | 300 seconds |
| `exiting` | 60 seconds |
| `claimed` | 120 seconds |
| `relaunching` | 120 seconds from each launch |

After the deadline, `expire` is the only legal move.
A keeper can expire an intent. A new request, or a replay of the same one, also expires an overdue intent in its workspace.
No timer runs. A status read reports the stored state only.

## Reach

Through the Host, a room can request an intent, arm the exit and cancel with `fail`.
The Host supplies the room, workspace and process identity. The wire cannot claim them.
Keeper claim, relaunch, verification and explicit expiry are functions of the `restart` crate. The Host refuses those events.
Thus an intent that starts through the Host ends as `failed` or `expired` unless another trusted program uses the crate.

Tests: `crates/restart/tests/lifecycle.rs`, `crates/dispatch/tests/planes.rs`.
