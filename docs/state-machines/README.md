# State machines

This folder holds one contract file for each state machine in the Athanor.
A state machine is a stored or long-lived value that decides which operation is legal next.

The first census ran on 2026-11-06. Subsequent contracts and updates live directly in this folder.

## Keep these files current

A change to a machine's states, transition writers, or rules updates its file in the same commit.
A finding that you cannot confirm stays marked `unverified`.
When a defect is fixed, move it from "Defects" to "Rules" with the commit that fixed it.

## Status values

- `census`: the file records the census. Nobody has ruled on it.
- `ruled`: Sol ruled on the open questions.
- `modeled`: a Bend2 model proves the rules.
- `hardened`: the code has one transition owner, and a test compares it with the model.

## Machines

The order is by risk. Persisted and cross-process machines come first.

| # | Machine | File | Layers | Status |
|---|---|---|---|---|
| 1 | Chat say lifecycle | [chat-say.md](chat-say.md) | GUI, Host, adapter | census |
| 2 | Hallway knock | [hallway-knock.md](hallway-knock.md) | SQL, hearth, origami, Host, adapter | ruled |
| 3 | Restart | [restart.md](restart.md) | SQL, akasha, Host, adapter | census |
| 4 | Docket | [docket.md](docket.md) | SQL, akasha | census |
| 5 | GIGA queue, review, and `GigaRoomWorker` | [giga.md](giga.md) | SQL, hearth, akasha, Host | census |
| 6 | Memory supersession, amendments, thread archive, and canon | [memory-supersession.md](memory-supersession.md) | SQL, akasha | census |
| 7 | Install journal and `current` | [install-current.md](install-current.md) | hearth, install-journal, release-store, athanor-install | ruled |
| 8 | Worker lifecycle | [worker-lifecycle.md](worker-lifecycle.md) | SQL, hearth, akasha, Host, adapter | census |
| 9 | Spells gatekeeper, casts, tier chains, and evals | [spells.md](spells.md) | Bend2, SQL, hearth, akasha, adapter | modeled |
| 10 | Orihon recording mode, folds, jobs, and live config | [orihon-mode.md](orihon-mode.md) | SQL, hearth, origami, Host | census |
| 11 | Spirits registry and `spirit_texts` revisions | [spirits.md](spirits.md) | SQL, akasha, Host | census |
| 12 | Medium and low machines | [minor.md](minor.md) | all | census |

## File shape

Each machine file has these sections, in this order:

1. **What it is**: one paragraph.
2. **States**: each layer's declaration, with `file:line`.
3. **Transitions today**: every writer, with `file:line`.
4. **Rules**: numbered invariants `L1`, `L2`, and so on, each marked `holds` or `broken`, with evidence.
5. **Defects**: illegal moves and illegal combinations that the code permits today.
6. **Target shape**: the single transition owner and the Bend2 scope.
7. **Open rulings**: the decisions that Sol must make.

## Cross-layer finding

No Postgres trigger guards a state-to-state edge on mutable status columns.
CHECK constraints limit column values and row shapes; append-only triggers protect ledger and evidence tables (`quest_events`, `orihon_folds`, `orihon_units`, `orihon_nodes`, `orihon_jobs`, `orihon_prefixes`, `restart.intent_events`, `worker_lifecycle` entries/dispositions).
Pure transition owners now live in `crates/hearth/src/machines/` (`hallway_knock.rs`, `knock_turn.rs`) and `laws/spell_gate/spell_gate.bend`.
Committed moves from Hearth machines emit `Transition` records (`crates/hearth/src/machines/mod.rs`) through `record_transitions` (`crates/akasha/src/insula_writer.rs:439`) into `insula.transitions` and `insula.transitions_daily` (`substrate/migrations/0045_insula_transitions.sql`).
Other machines still rely on Rust writers, some of which write string literals instead of a shared enum.

## Reliability order

Most defects have one of two shapes:

- **A wait with no exit.** A machine enters a waiting state, and no deadline or owner moves it out.
- **Two copies that disagree.** Two processes keep their own copy of one state, and the copies drift.

Fix order, by harm that Sol has seen:

1. Waits with no exit: chat-say D1, D2; hallway-knock D1, D2, D4; restart D2; docket submitted-without-exit; worker-lifecycle D2.
2. Loss of classification or authority: giga D2 (purge retires turn identities), memory-supersession cycles.
3. Copies that disagree: worker-lifecycle adapter replay, chat-say D3.
4. SQL transition guards for each persisted machine, after its Rust owner exists.
5. The `minor.md` machines.
