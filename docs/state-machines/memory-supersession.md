# Memory, canon, amendments, threads, and design-document supersession

## Clean core

Only the active room's registered operator can change its records. The Host grants commons canon separately. Canon reads require an active room and a known operator, then apply visibility to each record and its successor.

Akasha locks the target memory, canon entity or design document before asking Hearth to supersede or archive it. Both states are terminal. Archive returns the transition. A write returns the new ID and, for replacements, the predecessor's transition. A memory write remains provisional until its caller commits. An amendment appends to an active memory without changing its authority.

## Historical census (2026-11-06; refreshed 2026-12-23)

## What it is

A supersession replaces one stored record with a newer record.
The old row keeps its body and points to its successor.
Three tables use this pattern: `memories`, `named_entities` (canon), and `design_documents`.
Each table has its own columns, its own writer, and its own schema rules.
No shared contract connects the three.
This document also covers three adjacent lifecycles in the same store: append-only `memory_amendments`, active-to-archived thread membership (`thread_events` → `thread_event_archive`), and `presence_sessions.closed_at`.

The writers are in the `akasha` crate:

- Memory: `write_memory_tx`, `crates/akasha/src/remember/memory_write.rs:80-277`.
- Memory amendments: `amend_tx` and `memory_amend`, `crates/akasha/src/remember/amend.rs:54-195`.
- Thread membership archive: `archive_membership` and `memory_thread_leave`, `crates/akasha/src/remember/thread_leave.rs:48-223`.
- Canon: `canon_write`, `crates/akasha/src/canon.rs:140-269`.
- Design document: `design_document_write`, `crates/akasha/src/lesson/design/write.rs:58-158`.
- Presence: `crates/akasha/src/presence.rs:83-162`, called by the Host.

## States

### Memory (`substrate/migrations/0001_initial.sql:19-38`)

Two nullable columns hold the state: `superseded_by` (`0001:33`) and `archived_at` (`0001:34`).
No column names the state.
The effective states are `Current`, `Superseded`, and `Archived`.
`Superseded` and `Archived` are independent flags, so a row can be both.
The FK on `superseded_by` has no `ON DELETE` action (`0001:33`).

### Memory amendments (`substrate/migrations/0047_memory_amendments.sql:13-32`)

`memory_amendments` holds append-only non-superseding edges keyed by `(older_id, newer_id)`.
Each row records `changed` (trimmed, 1 to 500 chars), optional `keeps` (trimmed, 1 to 500 chars), `created_at`, and `created_by` (`0047:13-29`).
`memory_amendments_not_self` enforces `older_id <> newer_id` (`0047:21`).
An amendment never writes `superseded_by`, never sets `archived_at`, and never alters a memory's title or body (`0047:6-7`). Both memories retain retrieval authority.

### Thread membership archive (`substrate/migrations/0046_thread_membership_archive.sql:14-34`)

Thread membership has two tables with no status column:

- Active membership: row present in `thread_events`, with active links in `thread_event_links` and key in `memories.threads`.
- Archived membership: row moved to `thread_event_archive` (`0046:14-29`), keyed by the original `event_id` with `thread_id`, `memory_id`, `joined_at`, `previous_memory_id`, `next_memory_ids`, `refs`, `archived_at`, `archived_by`, and `reason` (trimmed, 1 to 500 chars, `0046:26-28`).

Active thread reads, Recall, and `memories.threads` read only active rows (`0046:8-9`). Rejoining the same thread inserts a new active `thread_events` row while keeping prior archive rows intact.

### Canon (`substrate/migrations/0015_canon_authority.sql:3-21`, `0048_operator_canon.sql:8-50`)

`authority` holds the state: `active`, `superseded`, or `archived` (`0015:4`, CHECK `0015:11-12`).
The shape CHECK (`0015:13-18`) ties `superseded_by` to the state:

- `active` requires `superseded_by` NULL.
- `superseded` requires `superseded_by` set.
- `archived` accepts any `superseded_by`.

Migration 0048 places canon on the operator axis (`0048:8-43`):

- `subject` (nullable FK to `operators(key)`), `scope` (`company`, `up`, `private`, default `company`), and `min_elevation` (nullable integer).
- `named_entities_scope_needs_subject`: `subject IS NOT NULL OR scope = 'company'` (`0048:28-31`).
- `named_entities_level_needs_up`: `(scope = 'up') = (min_elevation IS NOT NULL)` (`0048:37-40`).
- `named_entities_active_room_name_key` is dropped (`0048:45`) and replaced by `named_entities_active_room_subject_name_key` on `(room, (COALESCE(subject, '')), name) WHERE authority = 'active'` (`0048:47-49`).
- `substrate_refresh_semantic_vocabulary_sources()` includes only `entity.authority = 'active' AND entity.scope = 'company'` (`0048:51-66`).
- Every canon read and write visibility check shares `canon_scope::visible` (`crates/akasha/src/canon_scope.rs:5-9`), `visible_successor` (`canon_scope.rs:12-18`), and `visible_predecessors` (`canon_scope.rs:21-29`).

The successor also lists its predecessors in `supersedes[]` (`0015:6`).
The FK on `superseded_by` is `DEFERRABLE INITIALLY DEFERRED` (`0015:19-21`).
The Rust mirror is `CanonAuthority`, `crates/hearth/src/canon.rs:5-9`.

### Design document (`substrate/migrations/0012_design_documents.sql:3-19`)

`superseded_by` holds the state (`0012:13`).
The effective states are `Current` (NULL), `Retiring` (equal to its own `id`), and `Superseded` (another `id`).
`Retiring` exists only inside the writer transaction.
The FK uses `ON DELETE SET NULL` (`0012:13`).

### Presence session (`substrate/migrations/0030_presence_sessions.sql:55-68`)

`closed_at` holds the state: `Live` (NULL) or `Closed` (`0030:63`).
A CHECK requires `closed_at >= opened_at` (`0030:67`).

## Transitions today

| Machine | Move | Writer |
|---|---|---|
| Memory | → `Current` (new row) | `memory_write.rs:150-165` (upsert), `memory_write.rs:110-124` (paper boat) |
| Memory | `Current`/`Superseded` → body rewrite, state unchanged | upsert `memory_write.rs:155-160` |
| Memory | any → `Superseded` (point to the new row) | `memory_write.rs:206-226`, UPDATE `memory_write.rs:211-214` |
| Memory | → `Archived` | no production writer (test only: `crates/akasha/src/giga_worker/context_tests.rs:707`) |
| Amendment | absent → recorded `(older_id, newer_id)` | `amend_tx`, `amend.rs:133-144`; guards `amend.rs:65-131` |
| Amendment | recorded → unchanged (exact replay) | `amend_tx`, `amend.rs:125-131` (`already_amended = true`) |
| Thread | absent → active (`thread_events`) | `memory_write.rs:174-179`; `thread_join.rs` |
| Thread | active → archived (`thread_event_archive`), successors relinked, `memories.threads` updated | `memory_thread_leave` → `archive_membership`, `thread_leave.rs:57-110`, `thread_leave.rs:206-212` |
| Thread | archived → active (rejoin creates a new `thread_events` row, keeps archive row) | `memory_write.rs:174-179`; `thread_join.rs` |
| Canon | → `active` (new row) | INSERT `canon.rs:240-247`, row shape `canon.rs:106-138` |
| Canon | `active` → `superseded` | `canon.rs:217-230`, UPDATE `canon.rs:219`; guard `canon.rs:70` |
| Canon | → `archived` | no production writer (test only: `crates/akasha/tests/canon_integration.rs:258`) |
| Design | `Current` → `Retiring` | `write.rs:115-127`, guard `write.rs:93` |
| Design | → `Current` (new row) | INSERT `write.rs:129-131` |
| Design | `Retiring` → `Superseded` | `write.rs:132-147` |
| Design | `Superseded` → `Current` (successor deleted) | schema `ON DELETE SET NULL`, `0012:13`; no production deleter found |
| Presence | → `Live` (new row, or reopen of a `Closed` row) | `presence.rs:90-104` |
| Presence | `Live` → `Live` (ledger write) | `presence.rs:125-128`; refuses a `Closed` row at `presence.rs:135-140` |
| Presence | `Live` → `Closed` | `presence.rs:152-155` |

The callers:

- Memory: `write_memory_tx` gets `supersedes` from the remember command (`memory_write.rs:87`).
- Amendment: `memory_amend` (`amend.rs:154-195`) and remember calls invoke `amend_tx`, checking same room, unarchived status, visibility, `newer_date >= older_date`, and no reverse edge (`amend.rs:69-131`).
- Thread archive: `memory_thread_leave` (`thread_leave.rs:139-223`) takes `pg_advisory_xact_lock(thread_id)` (`thread_leave.rs:171-174`) before archiving and relinking.
- Canon: one transaction locks `(room, COALESCE(subject, ''), lower(name))` (`canon.rs:172-180`), locks visible predecessors (`canon.rs:181`, `canon.rs:45-55`), checks active conflicts in visible scope (`canon.rs:182-200`), supersedes predecessors, inserts the successor, and refreshes semantic vocabulary (`canon.rs:249-251`).
- Presence: the Host opens through `persist_presence` (`crates/host/src/server.rs:1219-1247`).
  It writes the ledger first, and on refusal it calls `presence_session_open` (`server.rs:1235-1240`).
  The open, compile, and settle commands call `persist_presence` (`server.rs:1307`, `server.rs:1429`, `server.rs:1463`).
- Presence: the Host closes at `server.rs:1511` and at `crates/host/src/server/context_session/identity.rs:252`.

The readers treat a memory as current only when both flags are NULL (`0015:65-66`).
`resolve_memory_references` reports both flags as "historical" reasons (`crates/akasha/src/recall/memory_reference.rs:190-196`).

## Rules

| # | Rule | Status | Evidence |
|---|---|---|---|
| L1 | Only a current record becomes superseded. | **broken for memory** | Canon `canon.rs:70`, `canon.rs:219`; design `write.rs:93`, `write.rs:116`; memory: see defect D1. |
| L2 | The supersession graph has no cycle. | **broken for memory** | See defect D1. Canon and design always point to a new row (`canon.rs:212-215`, `write.rs:129-134`). |
| L3 | A record does not supersede itself. | holds | Memory `memory_write.rs:208`; canon successor ID is new (`canon.rs:212-215`); design self-pointer clears at `write.rs:134`. No schema CHECK. |
| L4 | A superseded record stays superseded. | **broken in schema for design** | No production writer clears it. `ON DELETE SET NULL` (`0012:13`) clears it. See defect D4. |
| L5 | A predecessor and its successor are in the same room (and same operator for memory). | holds | Memory `memory_write.rs:212-213` (`room=$3 AND operator IS NOT DISTINCT FROM $4`); canon `canon.rs:46`, `canon.rs:56-60`. Design rows have no room. |
| L6 | Canon has at most one active entity for each `(room, subject, name)`. | holds for visible rows in the writer | Index `0048:47-49` (`named_entities_active_room_subject_name_key`) is case-sensitive on `name`. The writer checks `lower(name)` with `canon_scope::visible` at `canon.rs:182-200`. See defect D5. |
| L7 | Design has at most one current document for each `(system, doc_type, name)`. | holds | `0012:24-26` |
| L8 | Canon `supersedes[]` on the successor matches `superseded_by` on the predecessors. | holds in the writer | `canon.rs:134`, `canon.rs:219`. No schema link. |
| L9 | Every state has a writer. | **broken** | Memory `Archived` and canon `archived` have no production writer. See defect D3. |
| L10 | A closed presence row reopens only through an open command. | **broken across processes** (`unverified`) | See defect D6. |
| L11 | A ledger write never changes a closed presence row. | holds | `presence.rs:128`, `presence.rs:135-140` |
| L12 | A memory amendment never supersedes, archives, or alters either memory, and refuses self-edges, reverse edges, and older-dated `newer_id`. | holds | `0047:21`; `amend.rs:65-131` |
| L13 | Archiving thread membership preserves prior links in `thread_event_archive`, keeps the active chain contiguous, and allows rejoin as a new active row. | holds | `0046:14-29`; `thread_leave.rs:57-110`, `thread_leave.rs:171-174` |

## Defects

- **D1. Memory supersession repoints a superseded row and permits a cycle.**
  The UPDATE at `memory_write.rs:211-214` filters `room=$3 AND operator IS NOT DISTINCT FROM $4`, but still has no `superseded_by IS NULL` predicate.
  A memory that is already superseded gets a new successor.
  The successor can also be a superseded row, because the upsert at `memory_write.rs:155-160` returns an existing row in any state.
  The cycle sequence is: B supersedes A, then a rewrite of A with `supersedes = [B]`.
  The result is A → B and B → A.
  Only the self-skip at `memory_write.rs:208` exists.
- **D2. A memory rewrite keeps the old state.**
  The upsert SET list at `memory_write.rs:157-158` omits `superseded_by` and `archived_at`.
  A rewrite of a superseded memory changes its body, and recall still hides it (`0015:65-66`).
  The writer gets no warning.
- **D3. Two states have no production writer.**
  Memory `archived_at` has one writer, in test code (`context_tests.rs:707`).
  That test sets `archived_at` and `superseded_by` together, so the two flags combine.
  Canon `archived` has one writer, in test code (`canon_integration.rs:258`).
  The canon CHECK accepts `archived` with any `superseded_by` (`0015:16`).
- **D4. A design-document delete brings back its predecessor.**
  `ON DELETE SET NULL` (`0012:13`) makes the predecessor `Current` again.
  When another current row has the same identity, the unique index `0012:24-26` refuses the delete.
  The memory FK (`0001:33`) refuses the same delete instead.
  The three tables use different delete policies.
- **D5. The canon schema accepts two active names in the same `(room, subject)` that differ only in case.**
  `named_entities_active_room_subject_name_key` (`0048:47-49`) compares `name` directly rather than `lower(name)`.
  `canon_write` compares `lower(name)` only over rows matching `canon_scope::visible` (`canon.rs:182-191`).
  A direct SQL write—or a writer who cannot see an existing non-company row for the same `(room, subject)`—can create `Kodo` and `kodo` as two active entities.
- **D6. A ledger write reopens a closed presence row.**
  `persist_presence` calls `presence_session_open` when the ledger write refuses (`server.rs:1235-1240`).
  The compile and settle commands use this path (`server.rs:1429`, `server.rs:1463`).
  In one process, a close also removes the in-memory session (`crates/host/src/presence.rs:396`).
  Then `persist_presence` returns before writing and changes nothing.
  The reopen therefore needs a live in-memory session in a second process.
  The in-memory session lives in `PresenceRuntime.sessions`, `crates/host/src/presence.rs:47-48`.
  Whether two Host processes can serve one session is `unverified`.

## Target shape

1. **Owner: SQL trigger.** The states live only in rows, and test code and manual SQL write the rows directly.
   One `BEFORE UPDATE` trigger on each table owns the supersession move.
   The trigger refuses a move when the predecessor is not current.
   The trigger refuses a move when the successor is not current.
   The trigger refuses any move from a superseded state back to current.
   With these three refusals, the graph has no cycle: the last edge of a cycle would need a current successor that already has a successor.
   This fixes D1 and enforces L1 to L4 in the schema.
2. **Rust writers.** Keep the checks in `canon.rs`, `memory_write.rs`, and `write.rs` for clear refusal messages.
   Add `AND superseded_by IS NULL` to `memory_write.rs:211-214`, and refuse when the new memory is not current.
   The trigger stays the owner; the Rust check gives the message.
3. **Schema.** Change the canon CHECK to require `superseded_by` NULL for `archived` (`0015:16`).
   Make `named_entities_active_room_subject_name_key` (`0048:47-49`) index `(room, COALESCE(subject, ''), lower(name))`. This fixes D5.
   Use one delete policy on all three FKs (ruling R3). This fixes D4.
4. **Bend2 model.** Model one generic table: rows with `next: Option<id>`, and the events `Insert`, `Supersede(old, new)`, `Rewrite(id)`, and `Delete(id)`.
   Prove L1 to L4 and L7.
   The proof must fail on L2 against today's memory writer; this shows that it catches D1.
   Presence stays out of Bend2 scope: it has two states and one owner.
5. **Contract test.** CI runs the same random event sequences through the Bend2 model and through the triggers on a real Postgres, and compares the rows.
6. **Presence.** The owner is `crates/akasha/src/presence.rs`. Change only the Host caller after ruling R4.

## Open rulings

- **R1. D2: memory rewrite of a superseded row.** Proposal: refuse the rewrite and name the successor ID in the refusal. A silent rewrite of a hidden row loses the operator's correction.
- **R2. D3: the archived states.** Proposal: keep the columns, and define `archived` as a terminal state that excludes `superseded_by`. Add an archive command only when an operator asks for one. The readers already filter on `archived_at` (`0015:65`).
- **R3. D4: delete policy.** Proposal: use `ON DELETE RESTRICT` on all three FKs. A delete then never changes the state of another row.
- **R4. D6: presence reopen.** Proposal: only the open command reopens a closed row. Compile and settle on a closed row report `Degraded` and leave the row closed.
