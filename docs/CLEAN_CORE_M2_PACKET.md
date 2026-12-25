# Clean-Core Milestone 2 — Parallel Organ Fan-Out Packet

This packet defines Wave 2 on branch `refactor/clean-core` in `/home/solarisael/Projects/the-athanor-dev/clean-core` on `tower`.
Milestone 1 is locked, audited (`PASS / PASS`), and green (`cargo test`, `clippy -D warnings`, `scripts/guardrails.mjs`, and real PostgreSQL `substrate/verify_schema_v1.sh`).

## Hard Guardrails (Zero Exceptions)

1. **Workspace isolation (Lesson #450):** Work only in `/home/solarisael/Projects/the-athanor-dev/clean-core` or OVNFS overlays branched from it. Never edit `/home/solarisael/Projects/the-athanor`.
2. **OVNFS build rule:** Keep `CARGO_TARGET_DIR` on native `ext4` (for example `/tmp/athanor-clean-target-<organ>`) to avoid `ovnfs` `ESTALE` errors on `target/`.
3. **Version discipline (`AGENTS.md`):** Do not change version numbers anywhere.
4. **Stage lessons (`AGENTS.md`):** Before building or proving, execute every query in `lessons/build.jsonl` and `lessons/prove.jsonl` and attach complete lesson bodies to worker packets.
5. **Mechanical gate (`scripts/guardrails.mjs` + Lesson #460):**
   - Every production function: preferred `<= 10`, hard `<= 15` decision points.
   - Every production module: `<= 60` decision points.
   - Every crate: warn `50`, review `60`, refuse `> 70` decision points. Split crates only along real distinct owners, lifecycles, and public doors.
   - Zero `.unwrap()`, `.expect()`, `panic!`, or `#[allow(clippy::too_many_arguments)]` in production Rust code.
   - `crates/hearth-ids` and `crates/hearth` remain 100% pure (zero I/O, zero SQL, zero `tokio`, zero `serde_json::Value`, zero clock calls).
6. **Real boundary proof (Lessons #248 & #257):** Every SQL-backed organ must pass against a real temporary PostgreSQL database loaded with `substrate/schema_v1.sql` (zero mock-only database tests).

## Frozen Milestone 1 Foundation (Read-Only Dependencies for Wave 2)

- `crates/hearth-ids` — validated edge primitives (`RoomKey`, `CommonsOrRoomKey`, `OperatorKey`, `Slug`, `Sha256Hex`, `UuidLower`, `NonEmptyText`, `PositiveId`, `UnitFraction`, `Elevation`, `Rfc3339Timestamp`, `CalendarDate`, `VisibilityScope`).
- `crates/hearth` — all 12 explicit state-machine families in `crates/hearth/src/machines/*` with `StateAtom`, `Transition`, and full `LAWS.bend` spell parity.
- `crates/protocol` — internally-tagged `ClientCommand` union, `ClientEnvelope`, `EventMeta`, unified `Failure`, and idempotent boundary-aware `redact_secrets`.
- `substrate/schema_v1.sql` — squashed v1 PostgreSQL schema with full-row `BEFORE INSERT OR UPDATE` state-machine guards, `BEFORE TRUNCATE` append-only protection, GIGA D5 audit binding, and Worker L8 guards.

## Wave 2 Parallel Organ Slices (8 Disjoint Crates)

Each slice owns one crate directory under `crates/<organ>/` and depends only downward on `hearth-ids`, `hearth`, `protocol`, and `sqlx` (plus `async-nats` only in `origami`). Do not edit sibling crates.

| Slice | Crate | Owns (Tables) | Transplant from `origin/main` (Keep) | Cut / Rewrite Cleanly |
|---|---|---|---|---|
| 2.1 | `crates/akasha` | `memories`, `memory_amendments`, `named_entities`, `design_documents`, `spirits`, `spirit_texts`, `room_settings`, `spellbook_pages` | `recall/{trgm,content_lane,scope,profile}.rs`, `state.rs`, `backup.rs` RAII `TempList` + `PgResolution`, `spirits.rs` `PendingSpirit` RAII | Drop all 11 swallowed organs, drop 64-arm `native/mod.rs`, replace `serde_json::Value` in recall with typed structs, unify 3 embedding clients into 1 `EmbedClient` |
| 2.2 | `crates/origami` | `hallway_knocks`, `crane_outbox`, `orihon_units`, `orihon_nodes` + NATS JetStream | `boats/`, `orihon/redaction.rs`, `orihon/live/mod.rs` (`u128` tree math), `sea.rs`, `orihon_folder/engine.rs` `Gate` RAII | Split `orihon/live/store.rs` into clean `pg` vs `file` backends, retire legacy `orihon/folds/`, cache JetStream consumers per reconnect, drive `crane_outbox` via `hearth::machines::keeper_and_crane` |
| 2.3 | `crates/giga` | `giga_events`, `giga_candidates`, `giga_reviews` | Single-tx promotion logic & TypeSafe/Jev worker concept | Drive queue/review/worker strictly via `hearth::machines::giga`, deduplicate `_ALL_SQL`/`_ROOM_SQL`, accept narrow `RecallReader`/`MemoryWriter` traits instead of depending on `akasha` |
| 2.4 | `crates/docket` | `docket_goals`, `docket_quests`, `docket_attempts` | Lease & capability security invariants | Drive every transition via `hearth::machines::docket`, enforce `can_rearm_recurrent`, drop duplicated `sha256`/validator glue |
| 2.5 | `crates/restart` | `restart_intents` | Split capability fences, attempt-scoped rotated `successor_proofs`, `clock_timestamp()` after `FOR UPDATE` | Drive transitions via `hearth::machines::restart`, single authority (no second Host portable state machine) |
| 2.6 | `crates/insula` | `insula_transitions` + telemetry ingestion | `insula/transitions.rs` rollup + non-blocking bounded emitter | Pass `house_id` explicitly (remove hardcoded `"solarisael"`), zero `restart.intents` schema leaks |
| 2.7 | `crates/lessons` | `lessons` + isolated AST/regex triggers | `EXTENSION_LANGUAGES` single-source table | Isolate `ast-grep-core` + `tree-sitter-*` strictly inside this crate, replace 5 copy-pasted `write_*_lesson_tx` functions and untyped `Value` patches with typed `protocol::commands::memory::LessonWrite` |
| 2.8 | `crates/spells` | `spells`, `spell_tier_chains`, `spell_casts`, `spell_eval_runs` | `spells.rs` room-over-house `DISTINCT ON` resolution | Thin SQL store backed by `hearth::machines::spells` and `protocol::commands::runtime::SpellCastRecord` |

## Sub-Fan-Out Rule Inside Large Organs (`akasha`, `origami`)

Before fanning out files inside `crates/akasha` or `crates/origami`:
1. Lock the crate's small `src/lib.rs` public traits and domain structs first.
2. Fan out disjoint submodules (`recall/` vs `remember/` vs `canon/` vs `backup/`, or `hallways/` vs `cranes/` vs `orihon/`).
3. Merge, run `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `bun scripts/guardrails.mjs`, and real PostgreSQL proofs.
4. Hand back to Neon (Overseer of Taste) for blind adversarial diff review before starting Milestone 3 (`crates/host`).

## Live House Migration Note

A separate `crates/house-migrator` (or CLI subcommand in Milestone 4) will migrate existing live schema-53 House PostgreSQL data into a fresh `schema_v1.sql` database with lossless verification before any cutover.
