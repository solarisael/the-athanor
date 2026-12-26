# Orihon

Orihon keeps an append-only book of turns for each room.
Hearth owns the recording mode and the live view machine in `crates/hearth/src/machines/orihon.rs`.

## Recording mode

| From | Event | To |
|---|---|---|
| `off` | `set_log` | `log` |
| `off` | `set_fold` | `fold` |
| `log` | `set_off` | `off` |
| `log` | `set_fold` | `fold` |
| `fold` | `set_off` | `off` |
| `fold` | `set_log` | `log` |

- A room starts in `off`. A turn is refused while the mode is `off`.
- `log` stores the turn. `fold` also builds each missing summary.
- A request for the current mode is an illegal move. Read the status first.
- `crates/recording/src/lib.rs` changes the mode. A change to `fold` builds all missing summaries before it reports success.
- Mode changes and turn writes for a room take the same lock. A turn waits for a mode change that is in progress.
- PostgreSQL keeps the mode in `room_settings`. A Vault room keeps it in a control log outside the searchable notes.
- A recorded turn stays recorded if folding fails. The next fold builds the missing summaries. Do not send that turn again.

## Archive rules

- Turns count from zero with no gaps. The archive redacts known credential forms before storage.
- A leaf summary covers one turn. A branch covers two adjacent siblings and binds the digests of both.
- An exact retry of an entry succeeds. Changed content under the same key is refused.
- A turn is at most 1 MiB. A stored summary is at most 16 KiB.
- Summaries are local text extracts. No network service runs.

## Live view

| From | Event | To |
|---|---|---|
| `growing` | `exceed_budget` | `compacting` |
| `compacting` | `fit_within_budget` | `growing` |

The view is a folded prefix, then the newest turns as raw text. It is available only in `fold` mode.

- Compaction starts above the byte budget. It stops at or below the target, which cannot exceed the budget.
- If the widest summaries still do not fit, the view stays `compacting`. It never drops a turn to meet the target.
- `tail_units` sets the stride. With a stride of four and eight to eleven turns, the prefix covers turns 0 to 3. At twelve turns, it covers turns 0 to 7.
- With the same budget and target, the prefix bytes stay identical until the cut moves.
- If the raw tail exceeds 1 MiB, the request is refused. Request fewer turns.
- Each request builds the view from the archive, starting in `growing`. The view state is not stored, and its moves do not reach Insula.

`crates/orihon/src/view.rs` runs the view machine, and `crates/orihon-fold/src/view.rs` builds the reply.
`adapters/omp/orihon.ts` replaces archived exchanges in OMP context with that reply.

Tests: `crates/orihon/tests/orihon.rs`, `crates/orihon-fold/tests/adversity.rs`, `crates/dispatch/tests/orihon_fold.rs`, `adapters/omp/tests/orihon.test.ts`.
