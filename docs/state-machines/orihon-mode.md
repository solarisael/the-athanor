# Orihon recording mode, folds, jobs, and live configuration

Status: `census` (2026-12-23).

## Clean-core M2 archive rules

Install `orihon::install` after `schema_v1.sql`. Both archives append redacted units from zero without gaps in each room.
A leaf requires its unit. A branch requires its two ordered sibling nodes. The node digest binds the aligned span, exact source digests and summary.
An exact retry succeeds; changed evidence, missing sources and stale summaries fail. The file archive checks the room and coordinate on reopen.
The cache gate releases reservations on cancellation. Only a served call marks its writes fresh.
Each prefix has its own freshness lifetime. Scope and block hashes use byte lengths.
PostgreSQL saves lock an active spirit through insert. Units are limited to 1 MiB and summaries to 16 KiB. `next_seq` reports the exclusive end; `load_range` requires an exact half-open page of at most 64 units.

`View` accepts ordered leaves and verified sibling parents. `merge_down` returns Hearth transitions: exceeding the byte budget starts compaction, and reaching the lower target resumes growth. Missing parents leave the view compacting. `cut` and `render` expand folds across an exclusive unit boundary without changing the live view.

## Clean-core live view

The room starts in `off`. A change to `fold` fills in missing leaves and complete branches before it reports success. A concurrent capture waits for this step. The view uses stored summaries, not a network service.

`tail_units` sets the stride. Each stride moves one group of turns into the prefix. For example, a stride of four keeps turns 0 to 3 in the prefix while the archive grows from eight to eleven turns. Turn numbers start at zero. At twelve turns the prefix covers turns 0 to 7.

With the same budget and target, the prefix bytes stay identical within a stride. Only the tail grows. The tail holds fewer than two strides. If the tail exceeds 1 MiB, request fewer units. No view can discard a source turn to meet a byte target. If the widest available summaries cannot fit, the view stays in `compacting`.

The census below describes the legacy stack.

## Legacy census

## What it is

Orihon records a room's conversation into an append-only book and optionally compacts it into a live view.
Four linked machines govern this path: the per-session recording mode (`Mode` and `RecordingState`), the immutable fold and live tree evidence (`orihon_folds`, `orihon_units`, `orihon_nodes`, `orihon_prefixes`), the compaction job receipts (`orihon_jobs`), and the room's live compactor configuration (`orihon_live`).
Each spirit keeps per-spirit recording defaults and per-session recording state in `room_settings` (AKASHA) or `orihon/settings.json` (file rooms).
The persisted view rolling and merging machine (`orihon_views`) and the folder engine latches live in [minor.md](minor.md).

## States

### Recording mode and generation (`crates/hearth/src/orihon/mod.rs`, `crates/host/src/organ/orihon/mode.rs`)

- `Mode` (`hearth/orihon/mod.rs:10-16`): `off`, `log` (default), `fold`.
- `RecordingState` (`hearth/orihon/mod.rs:18-27`):
  - `mode`: `off`, `log`, or `fold`.
  - `generation`: UUID string that fences stale session captures and turns.
  - `generation_start_seq`: non-negative room sequence floor for the current generation.
  - `folder`: optional `FolderSettings` (`model`, `backend: local | hosted`, optional `runtime`, `hearth/orihon/mod.rs:36-74`).
- `RecordingDefaults` (`hearth/orihon/mod.rs:29-34`): per-spirit default `mode` and `folder` copied to new sessions.
- Validation (`host/organ/orihon/mode.rs:43-82`): `Mode::Fold` requires `folder` (`mode.rs:55-57`); `FolderBackend::Local` requires `MODEL:TAG` with no `runtime` (`mode.rs:60-71`); `FolderBackend::Hosted` requires a valid hosted route and operator OMP `runtime` (`mode.rs:72-80`).
- Storage: `room_settings` rows keyed as `{prefix}_<sha256(len(spirit), spirit, session)>` in PostgreSQL (`mode.rs:12-26`, `:109-182`), or `orihon/settings.json` under an exclusive `orihon/mode.lock` file lock (`mode.rs:197-310`).

### Fold and live evidence (`substrate/migrations/0039_orihon_folds.sql`, `0040_orihon_tree.sql`, `0041_orihon_live.sql`)

- `orihon_folds` (`0039:3-17`, extended by `0040:3-5`): immutable derived summaries at `level` 0..62 (`0040:5`). Trigger `orihon_fold_sources` (`0039:95-96`, scoped to `level < 2` at `0040:8-10`) checks exact raw source refs and SHA-256 `source_digest`. Trigger `orihon_fold_children` (`0040:12-89`) checks exact two-child geometry and digest for `level >= 2`. Trigger `orihon_folds_append_only` (`0039:98-100`) refuses UPDATE, DELETE, and TRUNCATE.
- `orihon_units` (`0041:89-105`), `orihon_nodes` (`0041:183-201`), and `orihon_prefixes` (`0041:244-250`): immutable live tree tables.
  - `orihon_nodes.method`: `verbatim` (`level = 0`, max 512 bytes), `joined` (`level > 0`, max 512 bytes), or `model` (requires `job` FK to an `accepted` job, max 16384 bytes) (`0041:189-200`, `:230-237`).
  - Triggers `orihon_unit_source` (`0041:145-147`) and `orihon_node_sources` (`0041:240-241`) enforce contiguous tiling and exact SHA-256 source and node digests.
  - Append-only triggers refuse UPDATE, DELETE, and TRUNCATE on all four live evidence tables (`0041:278-290`).

### Compaction jobs (`substrate/migrations/0041_orihon_live.sql:151-180`, `crates/origami/src/orihon/live/store.rs`)

- `orihon_jobs.outcome` (`0041:156`): `accepted`, `failed`, `cancelled`. Rust mirror: `Outcome` (`origami/orihon/live/store.rs:108-123`).
- `orihon_jobs.backend` (`0041:157`): `local`, `hosted`.
- `orihon_jobs.cost_status` (`0041:171`): `reported`, `unavailable`.
- Combination CHECKs (`0041:176-178`):
  - `(cost_status = 'reported') = (cost_usd IS NOT NULL)`.
  - `(cost_status = 'unavailable') = (cost_reason IS NOT NULL)`.
  - `(outcome = 'accepted') = (error IS NULL)`.
- Append-only trigger `orihon_jobs_append_only` (`0041:284-286`) refuses mutation after insert.

### Room live configuration (`substrate/migrations/0041_orihon_live.sql:252-259`, `crates/origami/src/orihon/live/store.rs:51-55`)

- `orihon_live` (`0041:252-259`): one row per `room` with `folder` (nullable JSON object) and `prefix_digest` (nullable FK to `orihon_prefixes(room, digest)`).
- Rust mirror: `LiveConfig { folder, prefix_digest }` (`store.rs:51-55`), persisted in `orihon_live` or `live/live.json` (`store.rs:1113-1135`).
- In-memory room owner (`crates/host/src/organ/orihon/live.rs:420-457`) tracks active `participants` sessions (bounded by `PARTICIPANTS`) and pauses when `participants` empties.

## Transitions today

| Machine | Move | Writer |
|---|---|---|
| Mode | absent → initialized from spirit defaults (`mode`, new UUID `generation`, current `next_seq`) | `load_or_initialize_pg`, `mode.rs:109-161`; `load_or_initialize_file`, `mode.rs:245-310`; called from `initialize_session`, `orihon/mod.rs:36-61` |
| Mode | `Off` → `Log` / `Fold` (mints new UUID `generation`, snapshots `generation_start_seq`) | `change_mode`, `change.rs:38-78` (`ModeWrite::NewGeneration`, `:64-66`); persisted by `save_pg` (`orihon/mod.rs:217-229`) or `save_file` (`orihon/mod.rs:301-307`) |
| Mode | `Log` ↔ `Fold`, or `Log`/`Fold` → `Off` (keeps `generation`, updates spirit defaults and session state) | `change_mode`, `change.rs:55-75` (`ModeWrite::Settings`); persisted at `orihon/mod.rs:221-229`, `:304-307` |
| Mode | `mode` change → live owner `Join` (on `Fold`) or `Leave` (on `Log`/`Off`) | `Effect::apply`, `orihon/mod.rs:97-108` |
| Folds | absent → immutable fold row (idempotent replay on identical content, refuses divergent content) | `orihon_fold_append`, `0039:102-128`, replaced by `0040:92-112` |
| Live jobs | → immutable `accepted` / `failed` / `cancelled` job row | `put_job` / `insert_job`, `store.rs:1047-1068`, `:1206-1235`; called from `host/organ/orihon/live.rs:883`, `:1276` |
| Live config | `folder` unset or changed on explicit `Fold` join → updated `orihon_live.folder` | `join`, `host/organ/orihon/live.rs:420-446` → `save_config`, `store.rs:1113-1135` |
| Live config | new turn `prefix` → insert `orihon_prefixes` and update `orihon_live.prefix_digest` | `begin_turn`, `host/organ/orihon/live.rs:910-928` → `put_prefix` + `save_config`, `store.rs:1137-1169`, `:1113-1135` |
| Participants | join on `Fold` or live turn; remove on `Leave` or unregistered session reconcile | `join`, `reconcile`, `host/organ/orihon/live.rs:420-457` |

The cross-machine links:

- Mode changes serialize with captures under `pg_advisory_xact_lock('orihon-mode:' || room)` (`mode.rs:84-96`) or `orihon/mode.lock` (`mode.rs:197-209`).
- Captures and live turns refuse a stale `generation` with `orihon_generation_changed` (`orihon/mod.rs:377-380`, `orihon/mod.rs:557-562`).
- Captures in `Mode::Off` write nothing and return `off_result` (`orihon/mod.rs:244-248`, `:313-315`).
- Live turns, `zoom(id, n)`, and `date(id)` require `Mode::Fold` (`orihon/mod.rs:133-155`, `:361-376`), and `begin_turn` refuses when `orihon_live.folder` is NULL (`host/organ/orihon/live.rs:903-909`).
- A model node in `orihon_nodes` cannot commit unless its `job` exists in `orihon_jobs` with matching `(room, level, idx)` and `outcome = 'accepted'` (`0041:230-237`).

## Rules

| # | Rule | Status | Evidence |
|---|---|---|---|
| L1 | Entering `Fold` always requires a valid `FolderSettings`. | holds | `mode::validate_policy` `mode.rs:51-82`; `change_mode` `change.rs:52-60`. |
| L2 | Leaving `Off` starts a new `generation` and advances `generation_start_seq` to the current book cursor. | holds | `change.rs:64-66`; `orihon/mod.rs:217-220`, `:301-303`. |
| L3 | A stale `generation` cannot append records or read a live turn view. | holds | `orihon/mod.rs:377-380`, `:557-562`. |
| L4 | `orihon_folds`, `orihon_units`, `orihon_nodes`, `orihon_jobs`, and `orihon_prefixes` are append-only and digest-verified. | holds | Triggers `0039:95-100`, `0040:8-10`, `0040:87-89`, `0041:145-147`, `0041:240-241`, `0041:278-290`. |
| L5 | `orihon_jobs` ties `cost_status` to `cost_usd`/`cost_reason` and `outcome = 'accepted'` to `error IS NULL`. | holds | CHECKs `0041:176-178`; `insert_job` `store.rs:1206-1235`. |
| L6 | `orihon_live.prefix_digest` always points to a stored `orihon_prefixes` row for the same room. | holds | Composite FK `0041:258`; `put_prefix` precedes `save_config` (`host/organ/orihon/live.rs:910-926`). |
| L7 | A `Mode::Off` session appends no records. | holds | `orihon/mod.rs:244-248`, `:313-315`. |

## Defects

- **D1. `RecordingState` has no SQL schema guard.**
  PostgreSQL stores `RecordingState` and `RecordingDefaults` as unstructured JSON in `room_settings` (`mode.rs:116-195`).
  No SQL CHECK or trigger validates `mode`, `generation`, `generation_start_seq`, or `folder`; malformed state fails only when Host reads it (`mode.rs:43-49`).
- **D2. `orihon_live` overwrites without a revision guard.**
  `save_config` (`store.rs:1113-1126`) upserts `folder` and `prefix_digest` with no version comparison.
  Single-room ownership (`OwnerLock`, `store.rs:484-533`) prevents concurrent writers today, but direct SQL or a stale restore can revert `folder` or `prefix_digest`.
- **D3. Active fold participants live in memory only.**
  `participants` (`host/organ/orihon/live.rs:420-457`) resets to empty on Host restart.
  A folding room stays paused after a restart until a session issues `orihon_mode` or `orihon_turn`.

## Target shape

1. **Pure mode step.** Extract `change_mode` (`crates/host/src/organ/orihon/change.rs`) into `crates/hearth/src/machines/` as a pure step function that emits `insula.transitions` records on mode changes.
2. **Evidence tables.** Keep the existing SQL triggers on `orihon_folds`, `orihon_units`, `orihon_nodes`, `orihon_jobs`, and `orihon_prefixes`; they already own immutability and digest integrity.
3. **Bend2 scope.** Optional for `Mode` transitions and `generation` fencing (`Off` → `Log`/`Fold` cursor boundary).

## Open rulings

- **R1. Structured `RecordingState` table (D1).** Proposal: keep `room_settings` JSON while only Host reads and writes it; promote to typed columns only if a second process reads Orihon recording mode directly.
- **R2. Participant recovery across Host restart (D3).** Proposal: keep in-memory `participants` and let the next `orihon_turn` re-join the session (`host/organ/orihon/live.rs:460`), because `orihon_live` already persists the room's `folder` and `prefix_digest`.
