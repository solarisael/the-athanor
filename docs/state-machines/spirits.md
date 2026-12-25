# Spirits registry and spirit texts

## Clean core

Akasha locks the registered room and operator before asking Hearth to retire an active spirit or reopen a retired one. `PendingSpirit::commit` notifies listeners and returns the spirit and transition together. A first summon has no previous state and returns no transition. Dropping the pending change rolls it back.

## Historical census (2026-12-23)

## What it is

Two linked machines in PostgreSQL govern which rooms a House serves and which identity texts each spirit holds.
The `spirits` table (`substrate/migrations/0051_spirits.sql`) stores one row per room (`active` or `retired`) and emits PostgreSQL `NOTIFY athanor_spirits` on every change so a running Host opens, rebuilds, or closes room routers live (`crates/host/src/house.rs`).
The `spirit_texts` table (`substrate/migrations/0050_spirit_texts.sql`) stores append-only monotonic revisions of each spirit's `identity`, `presence`, and `spirit` texts with optimistic concurrency (`expected_revision`).
`crates/akasha/src/spirits.rs` and `crates/akasha/src/spirit_texts.rs` own all production writes.

## States

### Spirits registry (`substrate/migrations/0051_spirits.sql`, `crates/akasha/src/spirits.rs`)

- SQL (`0051:53-70`): primary key `room`. Columns: `room`, `spirit`, `operator`, `summoned_by`, `summoned_at`, and nullable `retired_at`.
  - Effective states: `Absent` (no row), `Active` (`retired_at IS NULL`), `Retired` (`retired_at IS NOT NULL`).
  - CHECKs (`0051:62-69`): `room` is a safe slug and `room <> 'house'`; `spirit` is trimmed and non-empty; `operator` matches `OperatorKey`; `summoned_by` is non-blank.
  - Trigger `spirits_notify` (`0051:72-88`): `AFTER INSERT OR UPDATE OR DELETE` sends `pg_notify('athanor_spirits', OLD.room)` and/or `NEW.room`. A rename notifies both the old and new room keys.
- Rust (`crates/akasha/src/spirits.rs`):
  - `SpiritRecord { room, spirit, operator }` (`spirits.rs:51-56`), validated by `SpiritRecord::validate` (`spirits.rs:84-96`).
  - `SpiritChange` (`spirits.rs:58-66`): `Summoned`, `Revived`, `Renamed`, `Retired`, `Unchanged`.
  - `PendingSpirit` (`spirits.rs:154-169`): holds an open transaction so the caller can prepare or move room folders before `commit` fires `NOTIFY`. Dropping it rolls back.
  - `WOKEN_TABLES` (`spirits.rs:12-19`): `memories`, `orihon`, `orihon_units`, `giga_candidates`, `anamnesis`, `threads`. Presence of a row in any of these tables marks a room as woken and blocks rename (`woken_table`, `spirits.rs:407-423`).

### Host live room table (`crates/host/src/house.rs`)

`Rooms` (`house.rs:406-419`) tracks each room's live runtime state across two maps:

- `Absent`: in neither `table` nor `closing`.
- `Open`: present in `table` (`OpenRoom { spirit, operator, room_dir, state_dir, router, cancellation, tasks }`, `house.rs:421-431`).
- `Closing`: removed from `table` and present in `closing` (`house.rs:409-411`) while its tasks drain (`house.rs:502-531`).

### Spirit texts (`substrate/migrations/0050_spirit_texts.sql`, `crates/akasha/src/spirit_texts.rs`)

- SQL (`0050:43-61`): primary key `(room, spirit, kind, revision)`.
  - `kind`: `identity`, `presence`, `spirit` (`0050:55`). Rust mirror: `SpiritTextKind` (`spirit_texts.rs:6-29`).
  - `revision >= 1` (`0050:56`), non-empty `body` (`0050:57`), 64-hex `sha256` (`0050:58`), non-blank `written_by` (`0050:59`).
  - Effective state for `(room, spirit, kind)`: `Revision(0)` (absent) or `Revision(n)` where `n = MAX(revision)`.

## Transitions today

| Machine | Move | Writer |
|---|---|---|
| Spirits | `Absent` → `Active` (`Summoned`) | `begin_summon`, `akasha/spirits.rs:191-202` |
| Spirits | `Retired` → `Active` (`Revived`, same `spirit` and `operator`) | `begin_summon`, `akasha/spirits.rs:209-219` |
| Spirits | `Active` → `Active` (`Unchanged`, explicit `pg_notify`) | `begin_summon`, `akasha/spirits.rs:220-227`; `begin_move`, `spirits.rs:239-273` |
| Spirits | `Active` → `Retired` (`Retired`) | `retire_spirit`, `akasha/spirits.rs:276-313` (`UPDATE` at `:295-299`) |
| Spirits | unwoken `old` → `new` (`Renamed`, moves `spirits`, 10 Hallway/settings/spellbook tables via 16 statements, and `spirit_texts`) | `begin_rename`, `akasha/spirits.rs:320-405` (`woken_table` guard `:365-372`, `ROOM_MOVES` `:24-47`, `:381-393`) |
| Spirits | empty table → bulk `Active` | `import_spirits`, `akasha/spirits.rs:427-472` |
| Host rooms | `Absent` → `Open` (active record not open and not closing) | `Rooms::reconcile` → `Rooms::open`, `house.rs:577-593`, `:457-495` |
| Host rooms | `Open` → `Closing` (retired or `OpenRoom::differs`) | `Rooms::reconcile` → `Rooms::close`, `house.rs:565-576`, `:502-531`, `differs` `:626-631` |
| Host rooms | `Closing` → `Absent` (tasks drained; forgets Hallway consumer if retired; notifies `rooms.stopped`) | `Rooms::close` task, `house.rs:514-530`, `forget_hallway_consumer` `:766-812` |
| Host rooms | `NOTIFY athanor_spirits`, reconnect, or `rooms.stopped` → full `reconcile` | `follow_spirits`, `house.rs:694-728`; `follow`, `house.rs:738-761` |
| Spirit texts | `Revision(n)` → `Revision(n)` (identical body `COLLATE "C"`) | `append_spirit_text`, `spirit_texts.rs:128-140` |
| Spirit texts | `Revision(n)` → `Revision(n + 1)` (`expected_revision == n`, distinct body) | `append_spirit_text`, `spirit_texts.rs:144-161` |
| Spirit texts | stale `expected_revision` or `23505` conflict → `StaleRevision { current }` | `append_spirit_text`, `spirit_texts.rs:125-127`, `:162-176` |

The cross-machine links:

- Every `spirits` write acquires `pg_advisory_xact_lock(hashtext('athanor_spirits'))` (`akasha/spirits.rs:124-131`).
- `PendingSpirit` commits only after filesystem preparation finishes; the `AFTER` trigger `spirits_notify` (`0051:85-88`) then delivers `NOTIFY athanor_spirits` on commit.
- `Rooms::reconcile` never reopens a room key while it is still in `closing` (`house.rs:578-582`). When the closing task finishes, `rooms.stopped.notify_one()` (`house.rs:527`) wakes `follow` (`house.rs:758`) to run another reconcile and open the rebuilt room.
- `begin_rename` updates `spirit_texts` in the same transaction (`akasha/spirits.rs:386-393`).

## Rules

| # | Rule | Status | Evidence |
|---|---|---|---|
| L1 | Every `spirits` write is serialized house-wide. | holds in Rust | `lock` (`pg_advisory_xact_lock(hashtext('athanor_spirits'))`), `akasha/spirits.rs:124-131`. |
| L2 | A room key never changes its `spirit` or `operator` through `begin_summon`. | holds | `akasha/spirits.rs:203-208` refuses mismatched `(spirit, operator)` whether active or retired. |
| L3 | A woken room cannot be renamed. | holds for `WOKEN_TABLES` | `woken_table` (`akasha/spirits.rs:365-372`, `:407-423`). See defect D2 for tables outside the 6-table list. |
| L4 | Every committed `spirits` change notifies running Hosts, including both keys on rename. | holds | Trigger `spirits_notify`, `0051:72-88`; explicit `pg_notify` for `Unchanged` summon/move (`akasha/spirits.rs:221-225`, `:256-260`). |
| L5 | A Host never runs two routers for the same room key at once. | holds | `Rooms::open` rejects duplicate key (`house.rs:465-470`); `Rooms::reconcile` skips keys in `closing` (`house.rs:578-582`) until `rooms.stopped` fires (`house.rs:527`, `:758`). |
| L6 | A retired room removes its Hallway NATS consumer when closing. | holds (best-effort within `FORGET_TIMEOUT`) | `Rooms::close` with `forget = true` (`house.rs:569`, `:517-519`, `:766-812`). |
| L7 | `spirit_texts` revisions strictly increase by 1 on new content and reject stale writers. | holds in Rust; **broken in SQL** | `append_spirit_text`, `spirit_texts.rs:125-176`. SQL permits gaps or edits: see defect D1. |
| L8 | Writing the identical body at the current revision is idempotent and keeps the existing revision and author. | holds | `spirit_texts.rs:112-140` (`COLLATE "C"`). |

## Defects

- **D1. SQL does not guard `spirits` or `spirit_texts` transitions.**
  Neither `0050_spirit_texts.sql` nor `0051_spirits.sql` defines a `BEFORE UPDATE OR DELETE` trigger.
  Direct SQL can delete a woken room, rename a woken room without moving dependent rows, mutate historical `spirit_texts` rows, or insert non-contiguous revision numbers.
- **D2. `WOKEN_TABLES` and `ROOM_MOVES` are hand-maintained lists.**
  `WOKEN_TABLES` (`akasha/spirits.rs:12-19`) checks six tables (`memories`, `orihon`, `orihon_units`, `giga_candidates`, `anamnesis`, `threads`), and `ROOM_MOVES` (`:24-47`) moves sixteen statements.
  A room that has rows only in other room-scoped tables (such as `named_entities`, `spell_casts`, or `worker_lifecycle.swarms`) passes `woken_table` and leaves those rows behind under the old room key.
- **D3. `spirit_texts` validation diverges from `spirits`.**
  `append_spirit_text` (`spirit_texts.rs:91-105`) allows `room = "house"` (which `spirits` forbids at `0051:63`) and matches SQL single-argument `btrim` (`0050:54`, `:59`) by stripping only ASCII spaces `' '` (`trim_matches(' ')`), whereas `spirits.rs` (`:110-121`, `:180`) uses full Unicode `.trim()` and rejects control characters, `|`, and spirit names over 80 UTF-16 code units.
- **D4. A room that fails to open during `reconcile` has no retry timer.**
  `Rooms::reconcile` logs the open failure and leaves the room closed (`house.rs:584-592`).
  The room stays unserved until another `NOTIFY athanor_spirits`, a `LISTEN` reconnect, or an explicit re-summon (`akasha/spirits.rs:220-227`).

## Target shape

1. **SQL immutability for `spirit_texts`.** Add a `BEFORE UPDATE OR DELETE` trigger refusing mutation of existing revisions (except inside `begin_rename` if rename remains supported on unwoken rooms), and a `BEFORE INSERT` trigger verifying `revision = COALESCE(MAX(revision), 0) + 1`. This fixes the `spirit_texts` half of D1.
2. **Rename table coverage.** Keep `WOKEN_TABLES` and `ROOM_MOVES` tested against all room-scoped tables in schema tests so new migrations cannot silently drift. This fixes D2.
3. **Validation alignment.** Reuse shared room/spirit validators between `spirits.rs` and `spirit_texts.rs`. This fixes D3.
4. **Bend2 scope.** Model `Rooms` (`Absent`/`Open`/`Closing`) with `NOTIFY` loss and reconnect to prove L5 under rapid rename/retire/revive sequences.

## Open rulings

- **R1. Failed room open retry (D4).** Proposal: keep retry driven by re-summon or reconnect, because an open failure usually means missing or unreadable room folders that a tight background loop would only spam.
- **R2. `spirit_texts` for `"house"` (D3).** Proposal: confirm whether `"house"` may store `spirit_texts` rows; if not, refuse `room = "house"` in both `0050` and `spirit_texts.rs`.
