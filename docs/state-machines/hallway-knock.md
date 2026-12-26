# Hallway knock

A knock asks another room for one turn before a deadline.
It addresses a room, not a message or a session.
Hearth owns the stored states in `crates/hearth/src/machines/hallway_knock.rs`. `crates/origami/src/hallways.rs` applies them in PostgreSQL.

## Moves

| From | Event | To |
|---|---|---|
| `pending` | `claim` | `claimed` |
| `claimed` | `claim` | `claimed` |
| `claimed` | `settle_started` | `started` |
| `started` | `settle_completed` | `completed` |
| `claimed` | `settle_failed` | `failed` |
| `started` | `settle_failed` | `failed` |
| `claimed` | `expire` | `failed` |
| `started` | `expire` | `failed` |
| `pending` | `expire` | `expired` |

`completed`, `failed` and `expired` are terminal.
`expired` means that nobody claimed the knock. A claimed or started knock that runs out of time is `failed`.

## Rules

- Both rooms must be active, and the recipient must admit the sender. Creation, retry, claim and start all check this.
- If the recipient revokes admission, a claimed knock cannot start. A started knock can still complete or fail.
- An exact retry returns the same knock and does not extend its deadline. The sender, target, prompt and TTL must match.
- A claim lasts 30 seconds and never passes the knock deadline. After the claim expires, a new claim replaces the token.
- A started knock never changes hands and is never delivered again.
- Only the holder of the current token can settle. A second settlement is refused.
- Create, claim and settle first sweep all overdue knocks in a separate transaction. No timer does this. A refused request keeps the sweep.
- A caller cannot send `expire`. Only the database clock expires a knock.
- The Host keeps claim tokens in memory. A reopened room holds none. An unstarted claim can be claimed again, and a started knock fails at its deadline.

## Turn planner

`crates/hearth/src/machines/knock_turn.rs` plans the recipient's next action from its observations and elapsed time.
`KnockTurn` in `crates/sessions/src/knock.rs` keeps the clocks.

| Observed phase | Action within limits | Failure |
|---|---|---|
| `undelivered` | `deliver` | none |
| `delivered_awaiting_start`, `delivered_running` | `settle_started` | start not settled in 25 seconds, or knock expired |
| `delivered_ended` | `settle_started_and_completed` | start or completion not settled in 25 seconds |
| `start_settled` | `wait` | turn not started 60 seconds after delivery, or knock expired |
| `running` | `wait` | knock expired |
| `ended` | `settle_completed` | completion not settled in 25 seconds |

A turn can end before the start is acknowledged. Both acknowledgements are still necessary, in order.
A late observation cannot escape a deadline that has passed. A planner failure is final.
The planner is a library. No Host command or adapter runs it.

`KnockMirror` in `adapters/core/src/mirrors.ts` follows Host states and ignores a move backward.

Tests: `crates/origami/tests/hallways.rs`, `crates/sessions/tests/coordination.rs`, `crates/dispatch/tests/planes.rs`.
