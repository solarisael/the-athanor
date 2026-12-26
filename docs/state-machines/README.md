# State machines

A state machine is a stored or long-lived value that decides which operation is legal next.
Each file here states one contract: the legal moves, the code that applies them, and the rules that guard them.

`crates/hearth/src/machines/` owns every edge table.
Hearth has no I/O, clock, SQL or JSON parsing.
A store reads the current state under a lock, asks Hearth for the next state, writes it, and returns the `Transition`.

## Machines

| Contract | Hearth machine names | Writer |
|---|---|---|
| [Chat say](chat-say.md) | `chat_say` | `crates/sessions/src/chat.rs` |
| [Docket](docket.md) | `docket_goal`, `docket_quest`, `docket_attempt` | `crates/docket/src/` |
| [GIGA](giga.md) | `giga_queue`, `giga_review`, `giga_worker` | `crates/giga/src/` |
| [Hallway knock](hallway-knock.md) | `hallway_knock`, plus the turn planner | `crates/origami/src/hallways.rs`, `crates/sessions/src/knock.rs` |
| [Release activation](install-current.md) | `install_current` | `crates/install-journal/src/` |
| [Record authority](memory-supersession.md) | `record_authority` | `crates/akasha/src/` |
| [Orihon](orihon-mode.md) | `orihon_mode`, `orihon_view` | `crates/recording/src/lib.rs`, `crates/orihon/src/view.rs` |
| [Restart intent](restart.md) | `restart_intent` | `crates/restart/src/` |
| [Spell cast](spells.md) | `spell_cast` | `crates/spells/src/ledger.rs` |
| [Spirit](spirits.md) | `spirit_lifecycle` | `crates/akasha/src/spirits.rs` |
| [Worker](worker-lifecycle.md) | `worker_swarm`, `worker_instance` | `crates/worker-store/src/lib.rs`, `crates/vault/src/journal.rs` |
| [Keeper, crane and session lease](minor.md) | `omp_keeper`, `crane_outbox` | `crates/omp-keeper/src/lib.rs`, `crates/origami/src/cranes.rs` |

## Shared rules

- An event that is not in the edge table is refused. No state changes.
- A terminal state has no exit. Every other state has at least one.
- State and event names have one spelling for Rust, SQL and the wire. The `StateAtom` table in `crates/hearth/src/machines/mod.rs` owns it.
- `substrate/schema_v1.sql` repeats the edge rules in triggers for the PostgreSQL tables of these machines. A direct SQL update cannot skip an edge or change a terminal row.
- The spirit trigger checks only the initial state. Both spirit states can move to the other.
- The Orihon mode is a room setting. It has no SQL edge trigger.
- PostgreSQL stores decide time-based moves with the database clock, after they hold the row lock.

## Transition records

The Host writes committed moves to `insula_transitions` after the store commits (`crates/insula/src/transitions.rs`).
Telemetry never authorizes a move.
If the record fails on a command, the caller receives `telemetry_failed` with class `outcome_unknown`. The action is already committed, so do not repeat it blindly.
Background workers log a missed record and continue.
A Vault room counts moves in memory and stores no transition rows.
Release activation and the keeper do not write to Insula.

## Change a machine

1. Change the edge table in `crates/hearth/src/machines/`.
2. For a stored machine, change the matching trigger in `substrate/schema_v1.sql`.
3. Update the contract file here in the same commit.
4. Run `cargo test -p hearth`. `crates/hearth/tests/machines.rs` checks every state and event pair, name round trips, terminal states and dead ends.
