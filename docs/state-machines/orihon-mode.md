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
- A recorded turn stays recorded if folding fails. The next fold builds the missing summaries. Do not send that turn again unless it has a `source_turn_id`.
- `orihon_status` returns `since`: when capture last left `off`. A change between `log` and `fold` keeps it. A client that catches up after an outage must not send a turn that finished before it. OMP keeps its place in the session file, and Antigravity in a small file beside the conversation that holds step numbers and no text. PostgreSQL stores the time in `room_settings`. If an older Host changed the mode without saving `since`, PostgreSQL uses that last change instead. A Vault room takes it from the control log's file times.

## Archive rules

- Turns count from zero with no gaps. The archive redacts known credential forms before storage.
- A leaf summary covers one turn. A branch covers two adjacent siblings and binds the digests of both.
- An exact retry of an entry succeeds. Changed content under the same key is refused.
- A turn can carry an origin: harness, session, source turn, model and the time it was said. The origin is not part of the digest, so folds bind only what was said.
- A room holds one turn for each harness and `source_turn_id`. A replay returns the stored turn with `replayed: true`, even when its text differs. The recording lock covers the check and the write, and PostgreSQL also has a unique index. Task books follow the same rule inside each book.
- Transcript writers use `orihon_record` with the original time as `said_at`, stored to microseconds. The legacy House importer preserves existing page numbers and digests. It uses `session:source` for a single page when neither ID contains a colon and the key fits. Split, long and ambiguous records have a `:legacy-` suffix and the page number instead. The original metadata stays in the import snapshot.
- A Vault room keeps origins in `origin-<turn>` files beside the turns, bound to the turn's digest, and finds a replay through `turn-<hash>` files. The turn files do not change.
- A leaf summary starts with the session tag when the session differs from the turn before it.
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

`crates/orihon-pickup` selects the turns that a starting session or `wake` picks up.
It scans at most the newest 256 pages and stops at the caller's own last eligible turn. An older imported turn does not end the scan. It returns nothing in `off` or `quiet`.

Tests: `crates/orihon/tests/orihon.rs`, `crates/orihon-fold/tests/adversity.rs`, `crates/dispatch/tests/orihon_fold.rs`, `crates/dispatch/tests/orihon_provenance.rs`, `adapters/omp/tests/orihon.test.ts`.
