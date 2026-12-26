# Spirit

A spirit row binds one room to one operator and decides if the room is live.
Hearth owns the states in `crates/hearth/src/machines/spirits.rs`.
`crates/akasha/src/spirits.rs` applies them in PostgreSQL. Vault rooms come from Host configuration and have no spirit row.

## Moves

| From | Event | To |
|---|---|---|
| `active` | `retire` | `retired` |
| `retired` | `reopen` | `active` |

Neither state is terminal. A new row starts `active`. Its creation is not a move.

## Rules

- Only the registered operator can move a spirit, and only from its own room.
- A retired row has a retirement time. An active row has none.
- Room writes hold a shared lock on the active spirit row. Retirement waits for them, and later writes are refused.
- The move and its notification commit together. A dropped change rolls back.
- A commons room is permanently retired. The database refuses to reopen it.
- Renaming a spirit or an operator changes display names only.

## Live rooms

The notification only tells the Host to look again. `crates/house-runtime/src/spirits.rs` then reads the active rows and matches its routes to them.

- A retired or reassigned room loses its route and is cancelled at once. Its open work drains.
- A replacement for the same room opens only after that drain. Other rooms are not blocked.
- A lost listener reconnects and loads the full set again.
- A configured room list is a filter. It cannot reopen a retired room.
- Retirement removes the room's JetStream consumer. A House shutdown keeps it.

## Reach

`spirit_step` carries `retire` and `reopen`, but the Host accepts a command only from a routed room.
After the route of a retired room is gone, that room cannot send its own `reopen`. A trusted caller of the `akasha` crate must do it.
`begin_summon` also has no Host command.

Tests: `crates/akasha/tests/store.rs`, `crates/akasha/tests/commons.rs`, `crates/house-runtime/tests/lifecycle.rs`.
