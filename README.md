# The Athanor

**Make AI tools better at real work.**

The Athanor gives a tool-capable AI bounded access to projects, decisions,
lessons, and prior work. Retrieved records keep their source attached.
Corrected knowledge updates stale guidance without erasing history. You can
change the model or provider without starting the project from zero.

## Status

- Native Windows x64 ships an installer (`The-Athanor-<version>-windows-x64.exe`).
- Linux x64 ships a Host release archive (`The-Athanor-<version>-linux-x64.tar.gz`) and a systemd user deployment script (`substrate/deploy-local.sh`).
- Five adapters connect harnesses to the House: `adapters/omp`, `adapters/core`, `adapters/house-mcp`, `adapters/antigravity`, and `adapters/workspace-search`.
- The product version is `0.7.2` ([`package.json`](./package.json)). The Rust workspace crate version is `0.1.0` ([`Cargo.toml`](./Cargo.toml)).
- `HOST_API_VERSION` is `3` (`crates/protocol/src/host.rs`). The repository holds 53 SQL migrations (`0001_initial.sql` through `0053_spells.sql`), while `hearth::SUBSTRATE_SCHEMA_VERSION` and `installer/dependencies.json` pin schema version `51`.
- One Rust workspace holds the Host, AKASHA, Vault, Origami, Summoning, Protocol, Hearth, the installer, the OMP keeper, and the Pulse desktop window ([`Cargo.toml`](./Cargo.toml)).

## Choose your entrance

| You want to… | Start here |
|---|---|
| Understand what The Athanor is in plain words | [Explaining The Athanor](./docs/EXPLAINING_THE_ATHANOR.md) |
| Install or deploy a release | [Install](./INSTALL.md) |
| Use rooms, organs, Spells, and Pulse every day | [Usage](./USAGE.md) |
| Write a room identity contract | [Identity guide](./IDENTITY_GUIDE.md) |
| See how the processes fit together | [Architecture, as built](./docs/ARCHITECTURE.md) |
| Read the Spell reliability contract | [Spells](./docs/SPELLS.md) |
| Know what it cannot do today | [Limitations](./docs/LIMITATIONS.md) |
| Know what comes next | [Roadmap](./docs/ROADMAP.md) |
| Check the trust boundary | [Security](./docs/SECURITY.md) |
| Look up a House word | [Vocabulary](./docs/VOCABULARY.md) |
| Read the measurements | [Evidence](./docs/EVIDENCE.md) |
| Find an open defect | [Bugs](./BUGS.md) |

## What runs today

One Host process serves every active room of the House.
It binds one loopback listener and routes each room under `/room/<room>` (`crates/host/src/house.rs`).
The Host refuses any non-loopback bind (`crates/host/src/config.rs`).
One bearer token guards the Host (`crates/host/src/server.rs`).
The token proves local reach, not person identity.

The Host reads active rooms from PostgreSQL table `spirits` (`RoomSource::Spirits`) and follows `NOTIFY athanor_spirits` (`crates/host/src/house.rs`, `substrate/migrations/0051_spirits.sql`).
Use `athanor summon`, `athanor retire`, `athanor rename`, `athanor move`, and `athanor spirits` to manage rooms while the Host runs.
You do not restart the Host to add, retire, rename, or move a room.

### Harnesses and adapters

- **`adapters/omp`**: registers 64 OMP tools and slash commands (`adapters/omp/house-proof/tools.ts`, `restart-door.ts`, `worker-lifecycle.ts`, `index.ts`). House operations use Host API 3 commands; `kitten_lineage_status` stays a local adapter observation.
- **`adapters/core`**: shared TypeScript runtime for Host environment resolution, room session opening, state storage, model honesty, and Spell grading.
- **`adapters/house-mcp`**: stdio MCP server that exposes 50 House tools from `registerSolarisaelTools` to any MCP harness, omitting 13 OMP-only tools (`adapters/house-mcp/src/server.ts`).
- **`adapters/antigravity`**: Level 2 adapter and room wiring CLI (`adapters/antigravity/src/wire-room.ts`) for Google Antigravity MCP and lifecycle hooks.
- **`adapters/workspace-search`**: optional local repository search adapter.

The Host starts one OMP keeper for each harness in `harnesses.json` with `autoStart` enabled (`crates/omp-keeper/src/keeper.rs`).
The harness configuration parser refuses the retired `driver` field (`crates/athanor-install/src/harness/config.rs`).
On Windows, the service supervisor starts packaged PostgreSQL and NATS with JetStream (`crates/athanor-install/src/supervisor.rs`).

### Landed capabilities

- **Spells**: Git-owned spell definitions and PostgreSQL tables (`0053_spells.sql`) track portable tier chains, cast receipts, and eval scorecards ([`docs/SPELLS.md`](./docs/SPELLS.md)).
- **Dynamic Spirits**: PostgreSQL table `spirits` (`0051_spirits.sql`) and `athanor` CLI commands open, rebuild, or close rooms live.
- **Operator Canon**: Named entities support `subject` and `scope` on the operator axis (`0048_operator_canon.sql`).
- **Memory amendments and threads**: `amend_memories`, `remember` with `amends`, `thread_memories`, and `unthread_memories` keep history intact while marking current state (`0046_thread_membership_archive.sql`, `0047_memory_amendments.sql`).
- **Orihon live folding**: Durable room transcripts and background tree folding provide bounded session views (`0037_orihon.sql` through `0041_orihon_live.sql`).
- **Durable chat checkpoints**: Atomic room-local checkpoints preserve the bounded chat ring and drafts across Host restarts (`crates/host/src/chat.rs`).

### Pulse

Pulse is the web operator surface in `gui-prototype/`.
Pulse reads live room records, sends operator chat, writes operator-authored memories and paper boats through `/live/continuity/write`, and controls selected sessions.
Lessons, Hallways, and Docket records remain read-only in Pulse.
Each session command requires separate confirmation.
The proxy admits only routes listed in `gui-prototype/live-routes.json` and enforces loopback Origin and Host checks.
The bearer token stays in the proxy and never enters the browser.

Start Pulse from the repository root:

```powershell
bun gui-prototype/serve.ts
```

The proxy binds `127.0.0.1:4175`. `PULSE_ROOM` sets the default room (`kodo`), and `X-Athanor-Room` selects any configured room.
`gui-desktop` builds the same surface as a desktop window (`athanor-pulse`).
Read [Architecture § Pulse and UI surfaces](./docs/ARCHITECTURE.md#6-pulse-and-ui-surfaces) for the full contract.

## Vault and AKASHA

Vault is the database-free profile in `crates/vault`.
It searches Markdown, JSON, JSONL, and plain text across configured roots with BM25F and direct-content lanes.
Vault needs no PostgreSQL, embeddings, or GPU.

AKASHA (`crates/akasha`) adds PostgreSQL authority for canon, memories, typed lessons, GIGA candidates, Docket, Insula, Orihon, spellbooks, spirits, and Spells.
The Windows release bundles PostgreSQL 18.4-2, pgvector 0.8.6, and NATS Server 2.14.4 (`installer/dependencies.json`).
Read [Retrieval](./docs/RETRIEVAL.md), [Lessons](./docs/LESSONS.md), and [Hippocampus](./docs/HIPPOCAMPUS.md) for the contracts.

An adapter recognizes a folder as a room when it contains `.athanor-room.json`, `active_spirit.md`, or `.omp/runtime/athanor-house-state.json` (`adapters/omp/house-proof/room.ts`).

## Install

The release workflow (`.github/workflows/release.yml`) publishes two platform artifacts with SHA-256 checksums:

```text
The-Athanor-<version>-windows-x64.exe
The-Athanor-<version>-windows-x64.exe.sha256
The-Athanor-<version>-linux-x64.tar.gz
The-Athanor-<version>-linux-x64.tar.gz.sha256
```

- **Windows x64**: `installer/build-native-release.ps1` and `installer/athanor.iss` bundle the Host, substrate, OMP adapter, PostgreSQL 18.4-2, pgvector 0.8.6, and NATS Server 2.14.4.
  Immutable versions live under `%ProgramFiles%\Solarisael\Athanor\versions`. Mutable data lives under `%ProgramData%\Solarisael\Athanor` (`crates/athanor-install/src/layout.rs`).
- **Linux x64**: `installer/build-linux-host-release.sh` packages `athanor-host`, `athanor-substrate`, and `release-manifest.json`. Local systemd user deployments use `substrate/deploy-local.sh` and the XDG data root (`$XDG_STATE_HOME/athanor` or `$HOME/.local/state/athanor`, `crates/athanor-install/src/layout.rs`).

Read [Install](./INSTALL.md) for checksum verification, local deployment, Linux setup, upgrades, rollback, uninstall, and purge.
Read [Architecture § Installed layout](./docs/ARCHITECTURE.md#7-installed-layout) for installed paths.

## Components

Every workspace member and adapter lives in [`solarisael/the-athanor`](https://github.com/solarisael/the-athanor).

| Component | Owns |
|---|---|
| `crates/hearth` | Provider-neutral domain types and `SUBSTRATE_SCHEMA_VERSION` (`51`). |
| `crates/protocol` | Wire contracts, `HOST_API_VERSION` (`3`), commands, events, chat, and Presence types. |
| `crates/summoning` | Presence frames, Anamnesis requests, and paper boat types. |
| `crates/host` | Multi-room authenticated Host (`athanor-host`), `RoomSource::Spirits`, chat checkpoints, snapshots, and deltas. |
| `crates/akasha` | PostgreSQL authority (`athanor-substrate`): canon, memories, lessons, GIGA, Docket, Insula, Orihon, spirits, spellbooks, and Spells. |
| `crates/origami` | Paper boats, cranes, Hallways, and NATS delivery loops. |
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

The public interface specimen at <https://solarisael.github.io/the-athanor/> builds from `site/` via `scripts/build-pages.mjs` with static fixtures. It connects to no House.

## Documentation

Current documents appear in this list.
Dated records and superseded design plans live in [`docs/history/`](./docs/history/).

- [Install](./INSTALL.md): Windows installer, Linux archive and deploy, CLI commands, and rollback.
- [Usage](./USAGE.md): daily workflows, all 64 OMP tools, slash commands, Orihon, MCP, and Pulse.
- [Identity guide](./IDENTITY_GUIDE.md): room identity contracts, room state precedence, and spellbooks.
- [House](./HOUSE.md): the personal reason behind The Athanor.
- [Agents](./AGENTS.md): rules for agents changing this repository.
- [Bugs](./BUGS.md): live open defects.
- [Changelog](./CHANGELOG.md): release history and unreleased changes.
- [Explaining The Athanor](./docs/EXPLAINING_THE_ATHANOR.md): plain-language concept map.
- [For latent-space explorers](./docs/FOR_EXPLORERS.md): architectural argument.
- [Vocabulary](./docs/VOCABULARY.md): House terms and product names.
- [Architecture, as built](./docs/ARCHITECTURE.md): processes, doors, and installed layout.
- [Spells](./docs/SPELLS.md): four-layer Spell reliability contract and architecture.
- [Limitations](./docs/LIMITATIONS.md): current platform and product boundaries.
- [Roadmap](./docs/ROADMAP.md): planned work.
- [Security](./docs/SECURITY.md): trust boundary and access controls.
- [Evidence](./docs/EVIDENCE.md): measurements and dated proof.
- [Retrieval](./docs/RETRIEVAL.md): Recall and Vault contracts.
- [Lessons](./docs/LESSONS.md): typed lessons and repository query files.
- [Hippocampus](./docs/HIPPOCAMPUS.md): GIGA candidates and review authority.
- Adapters: [OMP](./adapters/omp/README.md), [Core](./adapters/core/README.md), [House MCP](./adapters/house-mcp/README.md), [Antigravity](./adapters/antigravity/README.md), [Workspace search](./adapters/workspace-search/README.md)
- [OMP keeper](./crates/omp-keeper/README.md)
- Crate features: [hearth](./crates/hearth/FEATURES.md), [protocol](./crates/protocol/FEATURES.md), [summoning](./crates/summoning/FEATURES.md), [host](./crates/host/FEATURES.md), [akasha](./crates/akasha/FEATURES.md), [vault](./crates/vault/FEATURES.md), [athanor-install](./crates/athanor-install/FEATURES.md)
- Pulse maps: [navigation](./gui-prototype/NAVIGATION_MAP.md), [lessons](./gui-prototype/LESSONS_MAP.md)

## License

The Athanor uses the Apache License 2.0. See [LICENSE](./LICENSE) and [NOTICE](./NOTICE).
