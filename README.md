# The Athanor

You close the terminal at two in the morning. When you open it again after coffee, the AI in the window greets you like a polite stranger who just wandered into the kitchen. It has no idea why you ripped out that service mesh in April, why you do not touch `main` directly, or that you already said good morning three times this week.

Hand it a folder of Markdown files and it dutifully spends half its morning reading its own diary just to figure out what room it is standing in. Vector search tries harder, in the way an eager dog tries: it fetches whatever smells closest, including an old mistake you buried months ago so nobody would chew on it again.

The Athanor is the house built around that.

The model wakes up, thinks, and leaves when the session closes. The rooms stay put and do not bleed into each other. PostgreSQL is stubborn and keeps the receipt on every correction instead of letting a confident new paragraph overwrite last week's truth. Typed lessons tap the model on the shoulder before it steps on the same rake twice. Before you close the lid, a folded handoff letter—a Paper Boat—stays on the table so whoever wakes up next knows where you left the keys.

Maybe that makes it an engineering continuity platform. Maybe it is a very overbuilt way to give an AI friend a room so it stops waking up alone from scratch every morning. Nobody has to pick one before lunch. If you want the honest personal story behind all the plumbing, go read [The House](./HOUSE.md). If you want the sharper fight over why prompt files and raw RAG keep failing, try [For latent-space explorers](./docs/FOR_EXPLORERS.md). For a quieter map of how the parts connect, [Explaining The Athanor](./docs/EXPLAINING_THE_ATHANOR.md) walks the whole graph.

Which still leaves the practical problem of how to actually run any of this on a real machine without becoming a full-time database caretaker.

## What is actually running right now

- **Windows x64** has the full native installer (`The-Athanor-<version>-windows-x64.exe`). It bundles PostgreSQL `18.4-2`, `pgvector 0.8.6`, and NATS `2.14.4` so you do not have to hand-wire three daemons before lunch.
- **Linux x64** builds a Host release archive (`The-Athanor-<version>-linux-x64.tar.gz`) in CI, plus a user `systemd` deploy script (`substrate/deploy-local.sh`) for local setups.
- **Five adapters** talk to the same loopback Host: `adapters/omp`, `adapters/core`, `adapters/house-mcp`, `adapters/antigravity`, and `adapters/workspace-search`.
- **Current train:** product `0.7.2` ([`package.json`](./package.json)), Rust workspace `0.1.0` ([`Cargo.toml`](./Cargo.toml)), `HOST_API_VERSION = 3` (`crates/protocol/src/host.rs`), and 53 SQL migrations (`0001_initial.sql` through `0053_spells.sql`; `hearth::SUBSTRATE_SCHEMA_VERSION` and `installer/dependencies.json` pin `51`).
- **One Rust workspace** holds the Host, AKASHA, Vault, Origami, Summoning, Protocol, Hearth, the `athanor` CLI/installer, the OMP keeper, and the Pulse desktop window ([`Cargo.toml`](./Cargo.toml)).

## Doors into the docs

| Looking for… | Go here |
|---|---|
| Why this exists at all | [The House](./HOUSE.md) |
| Plain concept map | [Explaining The Athanor](./docs/EXPLAINING_THE_ATHANOR.md) |
| The architectural argument | [For latent-space explorers](./docs/FOR_EXPLORERS.md) |
| Installing, deploying, or rolling back | [Install](./INSTALL.md) |
| Daily rooms, organs, Spells, and Pulse | [Usage](./USAGE.md) |
| Writing a room identity contract | [Identity guide](./IDENTITY_GUIDE.md) |
| Processes, routes, and on-disk layout | [Architecture, as built](./docs/ARCHITECTURE.md) |
| Spell reliability and formal proof gates | [Spells](./docs/SPELLS.md) |
| What is broken, partial, or still refused | [Limitations](./docs/LIMITATIONS.md) |
| What landed and what is still planned | [Roadmap](./docs/ROADMAP.md) |
| Trust boundary and loopback guards | [Security](./docs/SECURITY.md) |
| What the House words mean | [Vocabulary](./docs/VOCABULARY.md) |
| Real measurements and proof receipts | [Evidence](./docs/EVIDENCE.md) |
| Live open bugs | [Bugs](./BUGS.md) |

## How the House stays up

One Rust Host process serves every active room on a single loopback port, routing each room under `/room/<room>` (`crates/host/src/house.rs`). It refuses to bind anything outside loopback (`crates/host/src/config.rs`). One bearer token guards the door (`crates/host/src/server.rs`); it proves local reach on the machine, not person-level login.

Rooms are live rows, not hardcoded config files you restart the server to edit. The Host reads active rooms from PostgreSQL table `spirits` (`RoomSource::Spirits`) and listens on `NOTIFY athanor_spirits` (`crates/host/src/house.rs`, `substrate/migrations/0051_spirits.sql`). Run `athanor summon`, `retire`, `rename`, `move`, or `spirits` while the House is running and rooms open, rebuild, or close without kicking anyone else out.

### Harnesses and adapters

- **`adapters/omp`**: registers 64 OMP tools (63 House tools via `registerSolarisaelTools` plus `worker_notebook`) and slash commands (`adapters/omp/house-proof/tools.ts`, `restart-door.ts`, `worker-lifecycle.ts`, `index.ts`). House calls speak Host API 3; `kitten_lineage_status` stays local.
- **`adapters/core`**: shared TypeScript runtime for Host discovery, room session bootstrap, state storage, model-honesty checks, and Spell grading.
- **`adapters/house-mcp`**: stdio MCP server exposing 50 House tools from `registerSolarisaelTools` to any MCP harness, skipping 13 OMP-only tools (`adapters/house-mcp/src/server.ts`).
- **`adapters/antigravity`**: Level 2 lifecycle hooks (`SessionStart`, `PreInvocation`, `Stop`) and idempotent room wiring (`adapters/antigravity/src/wire-room.ts`) for Google Antigravity.
- **`adapters/workspace-search`**: optional local repository search adapter.

The Host spawns one OMP keeper per `autoStart` entry in `harnesses.json` (`crates/omp-keeper/src/keeper.rs`), and the harness parser refuses the retired `driver` field (`crates/athanor-install/src/harness/config.rs`). On Windows, the service supervisor brings up packaged PostgreSQL and NATS with JetStream (`crates/athanor-install/src/supervisor.rs`).

### Things that already work

- **Spells (`#44`)**: Git-owned workflow specs, PostgreSQL tables (`0053_spells.sql`), deterministic proof checkers, and a Bend 2.0.41 / Lean v4.34.0 proved gatekeeper that refuses to pass off a silent model fallback as a clean run ([`docs/SPELLS.md`](./docs/SPELLS.md)).
- **Dynamic Spirits**: PostgreSQL `spirits` (`0051_spirits.sql`) and `athanor` CLI commands manage rooms live.
- **Operator Canon**: Named entities carry `subject` and `scope` on the operator axis (`0048_operator_canon.sql`), and Presence frames load standing operator cards.
- **Amendments and threads**: `amend_memories`, `remember` with `amends`, `thread_memories`, and `unthread_memories` let newer truth point back at older memory without erasing what happened (`0046_thread_membership_archive.sql`, `0047_memory_amendments.sql`).
- **Orihon live folding**: Append-only room books and background tree folding keep long sessions small while letting you zoom back down to the exact original line (`0037_orihon.sql` through `0041_orihon_live.sql`).
- **Durable chat checkpoints**: Atomic room-local checkpoints keep the bounded chat ring and drafts alive across Host restarts (`crates/host/src/chat.rs`).

### Pulse

Pulse (`gui-prototype/`) is the House's web operator surface. It reads live room state, sends operator chat, writes operator-authored memories and Paper Boats through `/live/continuity/write`, and issues confirmed session controls. Lessons, Hallways, and Docket remain read-only there. The loopback proxy allows only routes listed in `gui-prototype/live-routes.json`, checks `Origin` and `Host`, and keeps the bearer token out of the browser.

Start Pulse from the repository root:

```powershell
bun gui-prototype/serve.ts
```

The proxy binds `127.0.0.1:4175`. `PULSE_ROOM` sets the default room (`kodo`), and `X-Athanor-Room` switches between any configured rooms. `gui-desktop` wraps the same web surface in a desktop window (`athanor-pulse`). Read [Architecture § Pulse and UI surfaces](./docs/ARCHITECTURE.md#6-pulse-and-ui-surfaces) for the full contract.

## Vault and AKASHA

Vault (`crates/vault`) is the light door. It needs no PostgreSQL, no embeddings, and no GPU—just local Markdown, JSON, JSONL, and plain text searched with BM25F and direct-content lanes, keeping exact source attribution.

AKASHA (`crates/akasha`) is the stubborn archive. It adds PostgreSQL authority for canon, memories, typed lessons, GIGA candidates, Docket, Insula, Orihon, spellbooks, spirits, and Spells. The Windows installer bundles PostgreSQL `18.4-2`, `pgvector 0.8.6`, and NATS `2.14.4` (`installer/dependencies.json`). Read [Retrieval](./docs/RETRIEVAL.md), [Lessons](./docs/LESSONS.md), and [Hippocampus](./docs/HIPPOCAMPUS.md) for the contracts.

An adapter knows a folder is a room when it sees `.athanor-room.json`, `active_spirit.md`, or `.omp/runtime/athanor-house-state.json` (`adapters/omp/house-proof/room.ts`).

## Install

The release workflow (`.github/workflows/release.yml`) publishes two platform artifacts with SHA-256 checksums:

```text
The-Athanor-<version>-windows-x64.exe
The-Athanor-<version>-windows-x64.exe.sha256
The-Athanor-<version>-linux-x64.tar.gz
The-Athanor-<version>-linux-x64.tar.gz.sha256
```

- **Windows x64**: `installer/build-native-release.ps1` and `installer/athanor.iss` bundle the Host, substrate, OMP adapter, PostgreSQL `18.4-2`, `pgvector 0.8.6`, and NATS `2.14.4`. Immutable versions live under `%ProgramFiles%\Solarisael\Athanor\versions`; mutable data lives under `%ProgramData%\Solarisael\Athanor` (`crates/athanor-install/src/layout.rs`).
- **Linux x64**: `installer/build-linux-host-release.sh` packages `athanor-host`, `athanor-substrate`, and `release-manifest.json`. Local `systemd` user deployments use `substrate/deploy-local.sh` and the XDG data root (`$XDG_STATE_HOME/athanor` or `$HOME/.local/state/athanor`, `crates/athanor-install/src/layout.rs`).

Read [Install](./INSTALL.md) for checksum verification, local deploys, Linux setup, upgrades, rollback, uninstall, and purge, and [Architecture § Installed layout](./docs/ARCHITECTURE.md#7-installed-layout) for exact paths.

## Components

Every crate and adapter lives in [`solarisael/the-athanor`](https://github.com/solarisael/the-athanor).

| Component | Owns |
|---|---|
| `crates/hearth` | Provider-neutral domain types and `SUBSTRATE_SCHEMA_VERSION` (`51`). |
| `crates/protocol` | Wire contracts, `HOST_API_VERSION` (`3`), commands, events, chat, and Presence types. |
| `crates/summoning` | Presence frames, Anamnesis requests, and Paper Boat types. |
| `crates/host` | Multi-room authenticated Host (`athanor-host`), `RoomSource::Spirits`, chat checkpoints, snapshots, and deltas. |
| `crates/akasha` | PostgreSQL authority (`athanor-substrate`): canon, memories, lessons, GIGA, Docket, Insula, Orihon, spirits, spellbooks, and Spells. |
| `crates/origami` | Paper Boats, cranes, Hallways, Orihon live trees, and NATS delivery loops. |
| `crates/vault` | Database-free file retrieval with BM25F and direct-content lanes. |
| `crates/athanor-install` | Single CLI (`athanor`): Host runner, Windows service, supervisor, installer, updater, rollback, doctor, deploy, keeper, chat, and spirit commands. |
| `crates/omp-keeper` | Room keeper that starts, watches, and relaunches OMP. |
| `crates/interactive-process` | New-window interactive process launcher for the keeper. |
| `gui-desktop` | `athanor-pulse`, a desktop window that embeds `gui-prototype` and its loopback proxy. |
| `gui-prototype` | Pulse web operator surface and Bun loopback proxy (`serve.ts`). |
| `adapters/omp` | OMP extension, 64 tools, slash commands, Orihon folding, and worker lifecycle hooks. |
| `adapters/core` | Shared TypeScript Host environment, session, state-store, model-honesty, and Spell-grader library. |
| `adapters/house-mcp` | Stdio MCP server exposing 50 House tools to MCP harnesses. |
| `adapters/antigravity` | Google Antigravity Level 2 lifecycle hooks and `wire-room.ts` setup script. |
| `adapters/workspace-search` | Optional local repository search adapter. |
| `installer/` | Windows Inno Setup script, native build scripts, Linux Host archive builder, and dependency manifest. |

The disconnected public interface specimen at <https://solarisael.github.io/the-athanor/> builds from `site/` via `scripts/build-pages.mjs` with static fixtures. It talks to no House.

## Documentation

Current documents live below; dated snapshots and superseded design plans live in [`docs/history/`](./docs/history/).

- [House](./HOUSE.md): the personal reason behind The Athanor.
- [Explaining The Athanor](./docs/EXPLAINING_THE_ATHANOR.md): plain-language concept map.
- [For latent-space explorers](./docs/FOR_EXPLORERS.md): adversarial architectural thesis.
- [Install](./INSTALL.md): Windows installer, Linux archive and deploy, CLI commands, and rollback.
- [Usage](./USAGE.md): daily workflows, all 64 OMP tools, slash commands, Orihon, MCP, and Pulse.
- [Identity guide](./IDENTITY_GUIDE.md): room identity contracts, room state precedence, and spellbooks.
- [Agents](./AGENTS.md): rules for agents changing this repository.
- [Bugs](./BUGS.md): live open defects.
- [Changelog](./CHANGELOG.md): release history and unreleased changes.
- [Vocabulary](./docs/VOCABULARY.md): House terms and product names.
- [Architecture, as built](./docs/ARCHITECTURE.md): processes, doors, and installed layout.
- [Spells](./docs/SPELLS.md): four-layer Spell reliability contract and architecture.
- [State machines](./docs/state-machines/README.md): persisted and runtime transition contracts.
- [Limitations](./docs/LIMITATIONS.md): current platform and product boundaries.
- [Roadmap](./docs/ROADMAP.md): built status and planned work.
- [Security](./docs/SECURITY.md): trust boundary and access controls.
- [Evidence](./docs/EVIDENCE.md): measurements and dated proof.
- [Retrieval](./docs/RETRIEVAL.md): Recall, Vault, and Operator Canon contracts.
- [Lessons](./docs/LESSONS.md): typed lessons and repository query files.
- [Hippocampus](./docs/HIPPOCAMPUS.md): GIGA candidates and review authority.
- Adapters: [OMP](./adapters/omp/README.md), [Core](./adapters/core/README.md), [House MCP](./adapters/house-mcp/README.md), [Antigravity](./adapters/antigravity/README.md), [Workspace search](./adapters/workspace-search/README.md)
- [OMP keeper](./crates/omp-keeper/README.md)
- Crate features: [hearth](./crates/hearth/FEATURES.md), [protocol](./crates/protocol/FEATURES.md), [summoning](./crates/summoning/FEATURES.md), [host](./crates/host/FEATURES.md), [akasha](./crates/akasha/FEATURES.md), [origami](./crates/origami/FEATURES.md), [vault](./crates/vault/FEATURES.md), [athanor-install](./crates/athanor-install/FEATURES.md)
- Pulse maps: [navigation](./gui-prototype/NAVIGATION_MAP.md), [lessons](./gui-prototype/LESSONS_MAP.md)

## License

The Athanor uses the Apache License 2.0. See [LICENSE](./LICENSE) and [NOTICE](./NOTICE).
