# Architecture, as built

Status: verified against source at commit `cf940f2` (2026-12-23).
The Host runs API version `3` (`HOST_API_VERSION = 3`).
PostgreSQL holds 53 SQL migrations (`0001_initial.sql` through `0053_spells.sql`).
`hearth::SUBSTRATE_SCHEMA_VERSION` and `installer/dependencies.json` pin `schemaVersion = 51`.

This document names current ownership and the source that implements it.
Measured results appear in [Evidence](./EVIDENCE.md).
Planned work appears in [Roadmap](./ROADMAP.md).
Limits appear in [Limitations](./LIMITATIONS.md).

## 1. The shape

```text
 Browser ──HTTP──▶ Pulse proxy (127.0.0.1:4175) ──HTTP + Bearer──▶ Host (127.0.0.1:8787)
                   serve.ts or pulse.exe             /room/<room>/...
                                                            │
                                                            ├── PostgreSQL (127.0.0.1:5432)
                                                            └── NATS JetStream (127.0.0.1:4222)
 OMP ──loads──▶ OMP adapter ───────────WebSocket + Bearer──▶ Host (same process, same port)
 MCP / Antigravity ─▶ house-mcp / hooks ─WebSocket + Bearer▶ Host (same process, same port)
 Native CLI and keeper ──▶ shared Rust domain execution ──▶ PostgreSQL
 athanor (no arguments) starts the Host for every room, then autoStart harnesses.
 Each keeper starts and watches one OMP session.
 On Windows, service `SolarisaelAthanor` owns only PostgreSQL and NATS.
```

Three rules hold the shape together:

1. Every listener binds loopback. The Host refuses non-loopback addresses (`crates/host/src/config.rs`). Adapters refuse Host URLs outside `127.0.0.1`, `localhost`, or `::1` (`adapters/omp/house-proof/host.ts`). Both Pulse proxies bind `127.0.0.1` (`gui-prototype/serve.ts`, `gui-desktop/src/main.rs`).
2. One bearer token serves the whole House. The Host checks it at the WebSocket upgrade and on each protected HTTP door (`crates/host/src/server.rs`). The token proves local reach, not human identity.
3. PostgreSQL owns durable AKASHA records, spirit records, spellbooks, and spell state. The Host owns shared room-state writes and derived context. Harnesses supply observations and execute model and tool actions.

## 2. Processes on one machine

| Process | Binary and arguments | Started by | Binds | Needs |
|---|---|---|---|---|
| Service (Windows) | `athanor.exe service` | Windows SCM | nothing | `current.json`, `runtime.json` |
| PostgreSQL | `versions/<v>/runtime/postgresql/bin/postgres.exe` (Windows) or system unit (Linux) | Windows service when `databaseMode` is `managed`, or system service manager | `127.0.0.1:databasePort` | `data/postgresql` |
| NATS | `versions/<v>/runtime/nats/nats-server.exe -js -c <protected-config>` (Windows) or system unit (Linux) | Windows service or system service manager | `127.0.0.1:natsPort` | `data/nats`, `secrets/nats-server.conf` |
| Host | `athanor` with no arguments | operator, `athanor start`, or systemd | `127.0.0.1:hostPort` and a control door on `127.0.0.1:0` | PostgreSQL and NATS ready, `runtime.json`, `runtime-secrets.json`, `harnesses.json` |
| Keeper | `athanor keeper --config <room>/.omp/runtime/omp-keeper.json` | Host for each `autoStart` harness, or operator | nothing | keeper config, installed substrate |
| OMP | `ompLaunch` from the keeper config | keeper | nothing | OMP provider auth |
| House MCP server | `bun adapters/house-mcp/src/server.ts` | MCP harness (for example Claude Code or Antigravity) | stdio only | room folder, Host token and House id |
| Native administration | `athanor-substrate` | operator or keeper operations | nothing | explicit native configuration |
| Pulse proxy | `pulse.exe` or `bun gui-prototype/serve.ts` | operator | `127.0.0.1:4175` | `runtime.json`, `runtime-secrets.json` |

Start order depends on the platform.
On Windows, the service starts managed PostgreSQL first and NATS second, waiting up to 90 seconds per port and reporting progress every 5 seconds (`crates/athanor-install/src/supervisor.rs`).
Before binding, the Host calls `service::ensure_running` (`crates/athanor-install/src/app.rs`).
On non-Windows systems, `service::ensure_running` polls PostgreSQL and NATS loopback ports for up to 90 seconds (`crates/athanor-install/src/service.rs:365-418`).
The system service manager (such as systemd) starts those daemons first.
Only `service::dispatch()` returns an unsupported-platform error off Windows (`crates/athanor-install/src/service.rs:360-363`).

After the Host binds, it starts each `autoStart` harness in file order and records failures without stopping (`crates/athanor-install/src/app.rs`).
When the Host exits, it stops only the harnesses it started.
On Windows, the service runs with no logged-in user; the Host, keepers, OMP, and Pulse run as user processes.

## 3. The Host

### 3.1 One process, many rooms

`house::start(HouseConfig, RoomSource)` runs one Tokio runtime and one listener (`crates/host/src/house.rs`).
`HouseConfig` holds the bind address, bearer token, House id, `DATABASE_URL`, and NATS settings.
The Host can start with zero rooms.
Each active room runs its own `server::Host` with its own cancellation token and task tracker.
One router dispatches `/room/<room>` and subpaths to that room; unknown rooms receive a 404 JSON refusal naming the room.

When PostgreSQL is configured, table `spirits` (migration `0051_spirits.sql`) is the live room list.
On first start with an empty table, the Host imports `rooms` from `runtime.json` once.
After import, the Host listens on `NOTIFY athanor_spirits`: it opens summoned rooms, closes retired rooms, and rebuilds rooms when spirit or operator changes.
No Host restart is required.
If the `LISTEN` connection drops, the Host reconnects with backoff and reloads the full table.

Each closed room drains in its own task so a slow room never blocks other rooms.
When a room leaves the active table, the Host removes its Hallway consumer `athanor-hallway-<room>-v1` with a 5-second broker timeout.
Use `athanor summon`, `athanor retire`, `athanor rename`, `athanor move`, and `athanor spirits` to update and inspect rooms live.

The Host builds one `HostConfig` per active record (`crates/athanor-install/src/app.rs`):

| Field | Source |
|---|---|
| `bind` | `127.0.0.1` plus `runtime.json` `hostPort` |
| `bearer_token` | `runtime-secrets.json` `hostToken` |
| `room`, `spirit`, `operator` | the `spirits` record (`operator` is required before import) |
| `room_dir` | `data/rooms/<room>` when present, else `roomsRoot/<room>` |
| `state_dir` | `data/rooms/<room>/host` for moved rooms, else `data/state/host/<room>` |
| `house_id` | `runtime.json` `houseId` |
| `session` | `app:<room>` |
| `database_url` | `runtime-secrets.json` |
| `nats_url`, `nats_auth` | `nats://natsHost:natsPort` plus the persistent Host service credentials |
| `knock_autonomy` | `ATHANOR_HOST_KNOCK_AUTONOMY`: `claim` (default) or `off` (`crates/host/src/config.rs`) |

Each House shares one lazy PostgreSQL pool of 8 connections, one Insula emitter, one NATS `DeliveryService` task, and one cancellation token (`crates/host/src/house.rs`).

### 3.2 Doors

All HTTP doors live under `/room/<room>` and use `POST` unless noted:

| Door | Owner | Auth | Notes |
|---|---|---|---|
| `GET /health` | `crates/host/src/server.rs` | **none** | status, `hostApi`, schema version, WebSocket path, cursor, delivery health, Insula health |
| `GET /spirits` | `crates/host/src/house.rs` | bearer | lists active rooms in the House |
| `/athanor/v1/ws` (upgrade) | `crates/host/src/server.rs` | bearer at upgrade | command WebSocket, see 3.3 |
| `/session` | `crates/host/src/portable.rs` | bearer | portable session attachment, status, command issue, and command status |
| `/athanor/v1/chat/snapshot`, `chat/say`, `room/state` | `crates/host/src/surface.rs` | bearer | Pulse chat and room surface |
| `/athanor/v1/continuity/status`, `continuity/write` | `crates/host/src/surface.rs` | bearer | Pulse continuity status and confirmed memory or paper-boat writes |
| `/athanor/v1/docket/board`, `docket/evidence`, `hallway/inbox`, `hallway/messages`, `memory/timeline`, `memory/read`, `lesson/timeline` | `crates/host/src/panel.rs` | bearer | read-only panel projections; room identity comes from `HostConfig` |
| `/athanor/v1/insula/events`, `vitals`, `trace`, `retention`, `spans`, `unverified-exit` | `crates/host/src/insula.rs` | bearer | only `events` writes to `insula.log` and `insula.vitals_minute` |

Panel and surface doors refuse query strings, allow 4 concurrent calls, and cap bodies at 64 KiB (`crates/host/src/panel.rs`).
Insula doors cap bodies at 512 KiB and batches at 128 events (`crates/host/src/insula.rs`).

### 3.3 The command socket

Text frames carry JSON commands; binary frames receive a refusal.
The Host validates the envelope before execution and checks House, room, embodied spirit, scope, and recipient (`crates/host/src/server.rs`).
Refusals emit `athanor.<projection>.command_refused`, or `athanor.command_refused` with an empty `projection_id` for unknown command types.
The shared bearer does not prove human identity, and `sender_session` stays caller-supplied.

Command families map to these projections (`crates/protocol/src/host.rs`):

| Projection | Commands |
|---|---|
| `recall_policy` | Subscribe, Resync, Acknowledge, SetRequestedMode, JudgedMode, Evaluate, CompleteRefresh, FailRefresh, InvalidateAfterCompaction |
| `context` | AnalyzeContext, ApplyRecallViewport, ContextLessonPlan, PrepareContext |
| `hallway` | ProjectHallwayInbox, ClaimHallwayKnock, SettleHallwayKnock |
| `akasha` | AkashaRecallQuery, AkashaLessonQuery |
| `presence` | PresenceOpen, PresenceCompile, PresenceSettle, PresenceClose |
| `routing` | RoutingStatus, RoutingDispatch, FamiliarStatus, SpellbookWrite (`athanor.spellbook.write`) |
| `lineage` | NormalizeLineage, SettleLineage |
| `shell` | LogConversation, PlanTriggerLessons, BraidTriggerLessons |
| `chat` | ChatSubscribe, ChatSay, ChatTurn, ChatDraft |
| `paper_boat_receipt` | PaperBoatReceiptSubscribe |
| `room` | RoomState |
| `organ` | OrganCall, with a closed operation enum covering memory, amendments, lessons, canon, Spells, Orihon, Hallway, Docket, GIGA, Anamnesis, and design docs |
| `judgment` | JudgmentRun |
| `lifecycle` | LifecyclePlan |

Knock claims and settlements verify current room identity.
Routing, familiar lookups, and conversation logs resolve paths strictly inside the configured room directory and refuse foreign directories before writing (`crates/host/src/server.rs`).

### 3.4 The chat ring

Each room keeps one bounded `ChatLog` holding at most 256 messages and 8 drafts (`crates/host/src/chat.rs`).
Atomic `chat.json` and `chat-drafts.json` checkpoints persist under the Host state directory.
Draft generations keep settlement order without rewriting history during streaming updates.
Write failures roll back in memory and return a refusal; a corrupt checkpoint refuses room startup.

Each message carries `sequence`, `author` (`Operator` or `Spirit`), `author_name`, `text`, `at`, `turn_id`, `steps`, `thinking`, and `outcome` (`crates/protocol/src/host.rs`).
The Host stamps `author_name` from room state (`identity.operator` or `identity.spirit`); callers never supply a name.
Operator lines enter via `chat/say` or `ChatSay`, spirit lines via `ChatTurn`, and live drafts via `ChatDraft`.
Deduplication uses `(author, turn_id)`.

### 3.5 Presence and durable Host state

Presence sessions key on the authenticated binding session (`crates/host/src/presence.rs`).
Each session keeps a frame, an authoritative ledger, an active contract, and at most 16 receipts.
A 64-entry replay ledger refuses any idempotency key reused with a different body.
Presence rows reload from PostgreSQL at Host startup (`crates/host/src/server.rs`).

The Host serializes room mutations and Recall policy writes under one room mutex (`crates/host/src/room_state.rs`, `store.rs`).
It preserves unknown state fields and the manual spirit body.
Prepared turn caches live in `context-turns/<digest>.json` under the Host state directory.
Presence advertises `RoomState` always, `Akasha` when PostgreSQL or NATS is configured, and `Receipts` when enabled.

### 3.6 Projections, operator axis, Orihon, and Spells

**Recall and Presence context.**
The Recall viewport holds at most 5 automatic candidates and 6 canon rows (`crates/host/src/viewport.rs`, `policy.rs`, `recall_plan.rs`).
Automatic passages cap at 384 Unicode scalar values; manual retrieval keeps full selected records.
Both automatic modes drop raw fallback chunks.
The Host keeps one visible Recall block and one visible Presence block, retiring stale topical evidence before refresh.
A Presence frame can carry an operator card of standing canon facts selected when the frame opens; see [Retrieval](./RETRIEVAL.md) and the archived design draft [history/2026-12-23-OPERATOR_CANON_DESIGN.md](./history/2026-12-23-OPERATOR_CANON_DESIGN.md).

**SQL operator axis.**
Migrations `0035_operator_axis.sql` and `0048_operator_canon.sql` add `units` (`ltree`), `operators`, memory operator scoping, and operator-scoped canon (`named_entities.subject`, `scope`, `min_elevation`).
Every memory retrieval lane shares the SQL visibility predicate in `crates/akasha/src/recall/scope.rs`, where readers see their own rows, `company` rows, historical null-operator rows, and permitted `up` rows along the `units` hierarchy.
Every canon read shares `crates/akasha/src/canon_scope.rs`, where readers see `subject IS NULL`, `company`, or their own `private` rows; `up` and `min_elevation` remain refused on canon writes (`crates/hearth/src/canon.rs:256-267`).
Per-request human login and person-level bearer authentication remain unbuilt.

**Worker routing and PostgreSQL spellbooks.**
Dispatch validates requests and returns `spawnPacket { tool: "task", args }` with `executed: false`; the Host never starts a worker (`crates/host/src/routing/dispatch.rs`).
Four lanes exist: `smol-scout`, `smol-executor`, `tester`, and `verifier`.
Table `spellbook_pages` (migration `0049_spellbook_pages.sql`) stores one page per scope (`house` plus room keys).
Familiar precedence runs requester room, then `house`, then other rooms; contested foreign names receive a refusal.
`SpellbookWrite` replaces the room's own page or the `house` page atomically (`crates/host/src/routing/spellbook.rs`).

**Orihon live fold tree.**
Orihon stores an append-only conversation book per room for provenance, never authority (`crates/origami/src/orihon/`).
The live Orihon engine builds a deterministic message-level binary tree of one-line summary nodes (`crates/origami/src/orihon/live/`).
The compactor in `crates/akasha/src/orihon_folder/` generates node summaries through local Ollama or the operator's hosted OMP gateway.

**Spells runtime and formal gatekeeper.**
A spell is a reusable House workflow split between Git and PostgreSQL ([Spells](./SPELLS.md)).
Git owns built-in definitions (`spells/<id>/spell.json`), fixture packs (`evals/spells/<id>/`), and formal laws (`laws/spell_gate/`).
PostgreSQL migration `0053_spells.sql` owns live registry state (`spells`), portable tier-to-model chains (`spell_tier_chains`), cast receipts (`spell_casts`), and dated evaluation scorecards (`spell_eval_runs`).
The pure state reducer and verdict laws live in Bend 2.0.41 (`laws/spell_gate/spell_gate.bend`, `LAWS.bend`, `PROOF.bend`), verified in CI against Lean v4.34.0.
Bend emits `laws/spell_gate/gate.mjs`, which `adapters/core/src/spell-gate.ts` wraps with strict edge validation so Linux and Windows execute the verified gate with zero Bend runtime dependency.

## 4. Harness adapters

### 4.1 OMP loading and compatibility

OMP loads `adapters/omp/index.ts` in a source checkout.
An installed Windows House loads the hash-verified component through `bin/athanor-omp-loader.ts` (`adapters/omp/installed-loader.ts`, `crates/athanor-install/src/omp.rs`).

Adapter `0.10.0` requires Host API `3` (`HOST_API_VERSION = 3`) and `schemaVersion = 51` (with migrations through `0053_spells.sql`).
The loader checks component compatibility and probes the running Host's `hostApi`.
It refuses an incompatible Host before loading.

### 4.2 Shared behavior and harness behavior

The Host owns room mutations, lesson selection, judgments, context preparation, memo persistence, and shared lifecycle decisions.
OMP owns tool registration, observed turn facts, context insertion, TTSR installation, model selection, message injection, compaction, handoff, and process exit.

The OMP adapter registers 64 tools: 63 House tools via `registerSolarisaelTools` (`adapters/omp/house-proof/tools.ts` plus `request_restart` in `adapters/omp/house-proof/restart-door.ts`) and `worker_notebook` in `adapters/omp/house-proof/worker-lifecycle.ts`.
House tools execute through Host commands; `kitten_lineage_status` stays a local observation.
The adapter never spawns substrate children.
Native CLI and Host share domain execution under `crates/akasha/src/native/`.

### 4.3 Context, replay, and identity

`athanor.context.lesson_plan` refreshes guards before `athanor.context.prepare`, including on replay and timeout paths.
Native context preparation returns harness-neutral blocks that the adapter anchors to the matching OMP turn (`crates/host/src/server/context_session/`, `adapters/omp/house-proof/context.ts`).
Previously sent blocks stay byte-identical while retirement metadata supersedes old Recall evidence and Presence contracts.

Replay requires matching identity, native frame, and active contract.
Acknowledged contracts never return to pending state.
Identity changes rotate derived blocks and retire the old contract while leaving `agentName` fixed and conversation history untouched.
Worker, chat, Knock, and restart text cannot apply operator directives.

### 4.4 Judgments and lifecycle

Native code owns Recall reranking, lesson sieving, mode proposals, and turn verdicts (`crates/host/src/judgment.rs`, `lifecycle.rs`).
The adapter passes a transient credential only when an eligible plan requires one, after native privacy checks run.
The credential never enters stored context or diagnostic receipts.

The Host selects chat work, assigns answer ownership, applies Knock deadlines, computes the boat safety margin, and authorizes restarts.
OMP supplies normalized observations and performs the exit-code handshake.

### 4.5 Native resources

The Host owns room-bound GIGA workers and House-level retention (`crates/host/src/organ/giga.rs`, `crates/akasha/src/native/retention.rs`).
Read-only GIGA queries do not start workers, and worker replacement waits for observed exit.
The Host publishes Hallway pointers with its own broker credentials under the generated NATS subject policy.

The complete OMP adapter contract is in [its README](../adapters/omp/README.md).

### 4.6 Non-OMP adapters

Three additional adapter packages share the same Host boundary:

- **`adapters/core`** ([README](../adapters/core/README.md)): shared TypeScript runtime for Host binding, room resolution, lifecycle calls, and four-state model honesty. It also wraps the verified spell gatekeeper (`spell-gate.ts`) and deterministic spell grader (`spell-grader.ts`).
- **`adapters/house-mcp`** ([README](../adapters/house-mcp/README.md)): stdio MCP server capturing `registerSolarisaelTools`. It exposes 50 House tools to MCP harnesses and excludes 13 OMP-only tools in `OMP_ONLY_TOOLS`.
- **`adapters/antigravity`** ([README](../adapters/antigravity/README.md)): Antigravity harness integration (`hook.ts`, `transcript.ts`, `wire-room.ts`) wiring `house-mcp` and `SessionStart`/`PreInvocation`/`Stop` hooks into `<room>/.agents/`.

## 5. The keeper

The keeper runs `ompLaunch[0]` with `ompLaunch[1..]` from `omp-keeper.json` (`crates/omp-keeper/src/config.rs`).
It refuses `--continue`, `-c`, `--resume`, and `-r` in `ompLaunch`; the keeper controls resume policy.
The first launch is fresh; a relaunch with a `Resume` intent appends `--resume <session_id>` (`crates/omp-keeper/src/keeper.rs`).
The child runs in `config.workspace` and receives two restart environment variables on relaunch.

While OMP runs, the keeper polls `try_wait` every 200 ms and checks `restart_status` every `watchIntervalSecs` (default 30).
It kills OMP only when an `exiting` intent passes its deadline.
Exit code 87 marks an armed restart; the keeper claims the intent, relaunches, and polls for `verified` every second.
When the Host is unreachable, the keeper retries every 2 seconds and logs every 60 seconds.
Substrate resolution reads `programRoot/current.json` and refuses symlinks and path escapes (`crates/omp-keeper/src/resolve.rs`).

## 6. Pulse and UI surfaces

Hearth names the control center.
Pulse serves the main web interface from `gui-prototype/` across 18 live proxy routes (`gui-prototype/live-routes.json`).
The [navigation map](../gui-prototype/NAVIGATION_MAP.md) lists all 19 screen families and their owners.

Two loopback proxies share `gui-prototype/live-routes.json`: `gui-prototype/serve.ts` under Bun and `gui-desktop/src/proxy.rs` inside `pulse.exe`.
Both keep the Host bearer outside the browser, enforce canonical `Host` and `Origin` headers on writes, and refuse cross-site Fetch Metadata.

`POST /local/rooms` returns configured room keys, the default room, and repair availability.
`X-Athanor-Room` selects a configured room per request; absent headers use the launch room, and unknown or repeated headers receive a refusal.
Session controls forward only `status`, `command`, and `commandStatus` after explicit selection and confirmation.
Continuity screens use `/live/continuity/status` and `/live/continuity/write`.
Desktop builds retain local repair routes; Bun reports repair unavailable.

A standalone WebAssembly spike lives in `gui-leptos-trial/`.
It uses its own `[workspace]` root (`leptos 0.8.22` CSR) and a loopback proxy calling only `POST /live/health`, outside the main Cargo workspace.
The earlier design draft is archived at [history/2026-12-23-LEPTOS_GUI_DESIGN_DRAFT.md](./history/2026-12-23-LEPTOS_GUI_DESIGN_DRAFT.md).

## 7. Installed layout

On Windows, `P` defaults to `%ProgramFiles%/Solarisael/Athanor` and `D` defaults to `%ProgramData%/Solarisael/Athanor`.
On Linux, `P` defaults to the executable's folder and `D` defaults to `$XDG_STATE_HOME/athanor`, else `$HOME/.local/state/athanor` (`crates/athanor-install/src/layout.rs:29-40`).
Setting both `ATHANOR_PROGRAM_ROOT` and `ATHANOR_DATA_ROOT` overrides `P` and `D` for `athanor` and CLI modes.
The Windows service ignores those overrides (`crates/athanor-install/src/service.rs`).

| Path | Content |
|---|---|
| `P/bin/athanor.exe`, `P/bin/athanor-omp-loader.ts` | executable and stable OMP loader (Windows) |
| `P/current.json` | `version`, `previousVersion`, `rollbackBackup` |
| `P/versions/<version>/` | `bin/`, `runtime/postgresql/`, `runtime/nats/`, `components/omp-keeper/`, `components/omp-adapter/`, `compatibility.json`, `release-manifest.json` |
| `P/components/omp-adapter/current.json`, `versions/<releaseId>/` | adapter component pointer and payloads |
| `D/config/runtime.json` | `databaseMode`, `databaseHost`, `databasePort`, `natsHost`, `natsPort`, `hostPort`, `schemaVersion`, `houseId`, `roomsRoot`, `operatorStateRoot`, `defaultRoom`, `rooms[{room, spirit, operator?}]`, `ompConfigPath`, `clientConfigPath` |
| `D/config/harnesses.json` | `format: 1`, `harnesses[{harnessId, autoStart, label, program, arguments, workspace, console}]` (`crates/athanor-install/src/harness/config.rs`) |
| `D/secrets/runtime-secrets.json` | `hostToken`, `postgresPassword`, `externalDatabaseUrl` with restricted ACL on Windows (or `D/host.token` on Linux) |
| `D/data/postgresql`, `D/data/nats`, `D/rooms/<room>`, `D/state/host/<room>`, `D/backups`, `D/logs` | runtime data, moved rooms, and Host state |
| `<room>/.omp/runtime/athanor-house-state.json` | operator, `embodiedSpirit`, `recallPolicy`; created once if missing |
| `<room>/.omp/runtime/omp-keeper.json` | keeper configuration |
| `%USERPROFILE%/.omp/agent/athanor/client.json` | format 2 client projection holding `hostToken` (Windows) |
| `%USERPROFILE%/.omp/agent/config.yml` | OMP extension registration (Windows) |

The installer never writes `harnesses.json`.
To add, retire, rename, move, or list active rooms without rebuilding a release or restarting the Host, run `athanor summon`, `athanor retire`, `athanor rename`, `athanor move`, or `athanor spirits`.
Each command updates table `spirits` and sends `NOTIFY athanor_spirits` to the running Host.

## 8. Contracts the code keeps

### 8.1 Invariants

1. PostgreSQL is authoritative for AKASHA records, authority state, source references, review state, outcomes, spirit records, spellbooks, spell state, and durable delivery records.
2. A transport owns delivery progress, never truth.
3. A model body is replaceable compute, never an identity.
4. Room authority requires an authenticated binding. The Host checks room identity behind a House-wide bearer; per-request human authentication remains unbuilt.
5. Generated candidates remain proposals until an authorized review or promotion contract grants authority.
6. Model inference starts from explicit evidence. Hidden token history never becomes an undeclared source.
7. User interfaces consume Host doors and events. They never touch PostgreSQL, NATS, model endpoints, or harness state directly.
8. Memory and canon reads enforce room scope, House commons, and SQL operator visibility predicates (`0035_operator_axis.sql`, `0048_operator_canon.sql`). Per-request human authentication remains unbuilt.
9. Every hard gate names its obligation and required proof.
10. Failure in optional cognition or transport never rewrites truth or blocks healthy local conversation.

### 8.2 Command envelope

`CommandMeta` carries schema, request, sender, recipient, correlation, scope, expiry, hop, and projection fields (`crates/protocol/src/host.rs`).
It has no `sender_operator`.
The semantic hash ignores identifiers and timestamps.
Replay behavior belongs to each native operation; the generic organ door does not make every write idempotent.
Events carry `EventMeta` with `projection_id`, `sequence`, and `state_hash`.

### 8.3 Snapshots and deltas

The Recall Policy projection emits one snapshot on `Subscribe` or `Resync` and typed deltas afterward (`crates/host/src/server.rs`, `crates/protocol/src/host.rs`).
No general bounded event-replay window exists; a client that misses a sequence requests a fresh snapshot.
Pulse polls chat snapshots, and the OMP doorman requests work through native lifecycle policy.

### 8.4 Hallway Knock timing

Knock claim and settlement use a 10-second Host timeout.
OMP polls every 2 seconds with transport backoff while the Host is unavailable.
Native lifecycle policy enforces a 25-second settlement deadline and a 60-second start deadline (`crates/host/src/lifecycle.rs`, `adapters/omp/house-proof/knock.ts`).

## 9. Related layer documentation

Detailed contracts for adjacent subsystems live in:

- [Retrieval](./RETRIEVAL.md): Vault, AKASHA, operator canon, threads, and memory amendments (`crates/akasha`, `crates/vault`).
- [Lessons](./LESSONS.md): typed lesson families, triggers, and guarded writes.
- [Hippocampus](./HIPPOCAMPUS.md): GIGA candidate capture, review, and promotion.
- [Spells](./SPELLS.md): spell layers, portable capability tiers, eval verdicts, and Bend/Lean `spell_gate`.
- [Evidence](./EVIDENCE.md) and [BUGS.md](../BUGS.md): measured proofs, CI suites, and tracked defects.
