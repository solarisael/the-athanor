# GIGA

GIGA turns captured conversation into candidates that a person or spirit reviews.
Hearth owns the queue, review and worker machines in `crates/hearth/src/machines/giga.rs`.
`crates/giga/src/` applies them in PostgreSQL.

## Queue moves

| From | Event | To |
|---|---|---|
| `pending` | `lease` | `leased` |
| `leased` | `complete` | `done` |
| `leased` | `retry` | `pending` |
| `leased` | `lease_expired` | `pending` |
| `leased` | `exhaust` | `dead_letter` |

`done` and `dead_letter` are terminal. No replay edge exists.

- Capture binds each source ID to one event per room and session. An exact retry returns the first event ID, also after retention removes the text.
- A lease lasts 300 seconds. Each claim opens one attempt with a new nonce.
- Settlement checks the room, attempt, nonce and expiry under lock. It checks the lease again after it inserts candidates.
- A timeout or temporary failure retries. Rejected work or invalid evidence exhausts at once. The fifth attempt is the last.
- Candidates commit together with `done`, and each cites captured sources only.
- Maintenance deletes only a terminal event that no candidate references. `pending` and `leased` events cannot be deleted. Source identities and the capture digest stay.

## Review moves

| From | Event | To |
|---|---|---|
| `pending` | `promote` | `promoted` |
| `pending` | `park_curio` | `curio` |
| `pending` | `dismiss` | `dismissed` |
| `curio` | `promote` | `promoted` |
| `curio` | `dismiss` | `dismissed` |
| `curio` | `revisit` | `pending` |

`promoted` and `dismissed` are terminal.

- Plain review refuses `promote`. Promotion must name its destination.
- Promotion commits the review, its audit row and one new memory or lesson in the same transaction. If the destination write fails, the candidate does not move.
- A promoted memory is private and belongs to the authenticated operator.
- A database trigger writes the audit row. Direct audit inserts are refused.

## Room worker moves

| From | Event | To |
|---|---|---|
| `idle` | `enable` | `running` |
| `idle` | `disable` | `disabled` |
| `idle` | `block_policy` | `blocked` |
| `disabled` | `enable` | `running` |
| `blocked` | `enable` | `running` |
| `blocked` | `disable` | `disabled` |
| `running` | `begin_close` | `closing` |
| `closing` | `closed` | `idle` |

- Only a `running` worker can claim. It handles one event at a time.
- `crates/house-runtime/src/background/mod.rs` runs one worker for each active PostgreSQL room. It uses `enable`, `begin_close` and `closed` only.
- By default, classification is local text selection with a five-second deadline (`crates/house-runtime/src/background/extraction.rs`), and no conversation text leaves the House.
- With the optional Jev judge on, a room outside `quiet` mode asks Jev first (`crates/jev-client`). Any Jev failure falls back to local selection in the same attempt, so an outage never uses up attempts. The deadline grows by the Jev GIGA timeout.
- A stopped worker leaves its lease to expire. A later claim recovers the event.

## Reach

The Host exposes candidate lists, queue health, maintenance, review and promotion for the caller's room.
`Store::capture` has no Host command and no adapter caller. The worker processes only events that are already in the queue.

Tests: `crates/giga/tests/postgres.rs`, `crates/dispatch/tests/research.rs`.
