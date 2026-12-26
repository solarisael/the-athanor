# Keeper, crane and session lease

The keeper and crane machines are in `crates/hearth/src/machines/keeper_and_crane.rs`.
The session lease and the Insula writer are small runtime contracts without a Hearth table.

## Keeper

`athanor keeper` supervises one OMP command line and starts it again on request.
`crates/omp-keeper/src/lib.rs` runs the machine. `installer/keeper-session.ts` is the OMP side.

| From | Event | To |
|---|---|---|
| `supervising` | `child_exit_87` | `querying_status` |
| `supervising` | `halt` | `halted` |
| `querying_status` | `intent_ready` | `claiming` |
| `querying_status` | `no_intent` | `halted` |
| `claiming` | `claimed` | `relaunching` |
| `claiming` | `halt` | `halted` |
| `relaunching` | `spawned` | `verifying` |
| `relaunching` | `halt` | `halted` |
| `verifying` | `verified` | `supervising` |
| `verifying` | `halt` | `halted` |

- One keeper lock exists for each room. It covers every child until the last one is reaped.
- Only exit code 87 asks for a restart. Any other exit code ends the keeper with that code.
- The old instance must still hold a live session lease and must not own chat.
- The claim drains the inbox once. It must hold exactly one restart control and no messages.
- A lost or ambiguous reply halts the keeper. It never retries a claim.
- Each child has a new instance ID. A successor must attach within 20 seconds and still be running.
- Shutdown stops the child and halts.
- Moves go to standard error, not to Insula. The keeper does not use a [restart intent](restart.md).

Tests: `crates/omp-keeper/tests/keeper.rs`.

## Crane outbox

A crane is a signed pointer to a stored paper boat. JetStream carries the pointer, and PostgreSQL keeps the boat.
`crates/origami/src/cranes.rs` runs the outbox.

| From | Event | To |
|---|---|---|
| `pending` | `lease` | `leased` |
| `leased` | `publish` | `published` |
| `leased` | `retry` | `pending` |
| `leased` | `exhaust` | `dead_letter` |

`published` and `dead_letter` are terminal.

- The boat, its receipt and the `pending` crane commit together.
- A publish lease lasts 30 seconds. A stale holder cannot settle it.
- A failed publication waits one second for each attempt made. An expired lease returns to `pending` for one second.
- A crane has five publish attempts. A failed fifth attempt moves it to `dead_letter`. If its holder disappears, the next lease check does this without another publication.
- `published` means that JetStream accepted the pointer. It does not mean that a room read the boat.
- The receiver checks the signature, room, age and boat digest. It accepts only a boat newer than the last one.
- Accepted and duplicate deliveries are acknowledged after commit. An invalid delivery is recorded, then ended. A temporary failure requests delivery again.

Tests: `crates/origami/tests/boats.rs`, `crates/house-runtime/src/background/tests/mod.rs`.

## Session lease

`crates/portable/src/ledger.rs` tracks the live sessions of a room in both storage modes.
An instance goes from attached to retired. It never returns.

- A lease lasts 30 seconds, and a heartbeat renews it. Detach or expiry retires the instance and discards its inbox.
- An instance ID cannot be used again while it is in the room's history of 4,096 retired IDs.
- A room has at most one chat recipient. A second one is refused while the first is live.
- Delivery empties the inbox before the reply returns. If the reply is lost, the messages are not sent again.
- A queued control is a request. It does not prove that the session acted.
- A room holds at most 256 live instances. An inbox holds at most 256 messages and controls together.
- A damaged ledger, or one from another room, is refused. It is never treated as empty.

Tests: `crates/portable/tests/registry.rs`.

## Insula writer

`crates/insula/src/emitter.rs` offers a buffered writer that goes from accepting to draining to stopped.
The Host does not use it. The Host writes each transition directly.

- `try_emit` never waits. A full queue, a closed writer or an invalid move returns the item to the caller.
- The queue holds at most 512 items, plus one in progress.
- Shutdown closes admission for every clone, then drains for at most five seconds.
- A failed write does not stop later items and is not retried.
- The report counts items as processed or unaccounted. A writer that is dropped without shutdown can lose items.

Tests: `crates/insula/tests/postgres.rs`.
