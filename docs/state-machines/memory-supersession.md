# Record authority

Memories, canon entities and design documents share one authority machine.
Hearth owns it in `crates/hearth/src/machines/authority.rs`.
`crates/akasha/src/authority.rs` applies it in PostgreSQL. `crates/akasha/src/remember.rs` applies it to commons memories.

## Moves

| From | Event | To |
|---|---|---|
| `active` | `supersede` | `superseded` |
| `active` | `archive` | `archived` |

Both targets are terminal. An archived or superseded record never becomes active again.

## Rules

- A record starts `active`. A replacement is a new record. It never rewrites the old one.
- The new record and the old record's move commit together. A refused replacement leaves no new record.
- A superseded record must point to a record that is active at that moment. Terminal rows are immutable, so a supersession cycle cannot form.
- A superseded record has a successor and no archive time. An archived record has an archive time and no successor.
- One active canon entity can hold a name for each owner and subject. One active design document can hold a slug in each room.
- The caller must be the registered operator of an active room. The lock on the spirit row holds off retirement until commit.
- A room changes its own records only. Canon and commons rules below are the exceptions.

**Commons memory.** Commons rooms stay retired, so no session can embody one.
An active room can write a memory there. Only the operator who wrote it can replace it. Paper boats are excluded.

**Canon.** A room write names that room as owner. The store can also write House canon with a separate commons grant, but Host commands carry room authority only.
A canon reader never sees a hidden successor.

**Design documents.** A replacement keeps the system, type and name unless the caller sets `allow_identity_change`.

## Amendments

An amendment adds text to an active memory. It does not move the memory's authority.
The author can amend a memory in the current room or the commons, regardless of scope.
Paper boats do not accept amendments.
Amendments are append-only.
The memory stays active. Recall returns the correction strings in append order; prepared context prioritizes the newest within its row budget.

## Thread membership

Thread membership is a relation, not a Hearth machine. `crates/memory-threads/src/` owns it.

- A thread and its members belong to one room. Joining or leaving never changes a memory.
- A new member follows the latest earlier member that the caller can read. Existing links stay, and a cycle is refused.
- Leaving writes an append-only archive row with a reason, then joins the successors to the predecessor.
- Repeated joins and leaves succeed without a second change.
- An archived memory cannot join.

## Reach

Host commands supersede records through memory, canon and design writes.
Archive functions exist in the `akasha` crate without a Host command.

Tests: `crates/akasha/tests/store.rs`, `crates/akasha/tests/commons.rs`, `crates/memory-threads/tests/postgres.rs`.
