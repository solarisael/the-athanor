# The Athanor

**Give your AI a house that outlives the model.**

Most "AI memory" setups are either a folder of Markdown files your agent burns half its context rereading on every wake, or a vector database that cannot tell a decision you made yesterday from a mistake you fixed in May. Close the session or switch providers, and the room resets to zero.

The Athanor builds the house around the model instead. Models are replaceable bodies. The House keeps the rooms, the canon, the memories, the scars (typed lessons), the handoff letters (paper boats), and the deterministic Rust organs that retrieve and guard them. Every retrieved line carries its source, every correction keeps its history, and nothing becomes truth just because a cosine score ranked it first.

- Want the honest, personal reason this exists? Read [The House](./HOUSE.md).
- Want the sharp architectural argument? Read [For latent-space explorers](./docs/FOR_EXPLORERS.md).
- Want the plain-English map first? Read [Explaining The Athanor](./docs/EXPLAINING_THE_ATHANOR.md).
- Want the cold specs and commands? Keep reading.

## Where things stand today

- **Windows x64** ships a full native installer (`The-Athanor-<version>-windows-x64.exe`) bundling PostgreSQL `18.4-2`, `pgvector 0.8.6`, and NATS `2.14.4`.
- **Linux x64** ships a Host release archive (`The-Athanor-<version>-linux-x64.tar.gz`) plus a user `systemd` deploy script (`substrate/deploy-local.sh`).
- **Five adapters** connect harnesses to the same loopback Host: `adapters/omp`, `adapters/core`, `adapters/house-mcp`, `adapters/antigravity`, and `adapters/workspace-search`.
- **Current versions:** product `0.7.2` ([`package.json`](./package.json)), Rust workspace `0.1.0` ([`Cargo.toml`](./Cargo.toml)), `HOST_API_VERSION = 3` (`crates/protocol/src/host.rs`), and 53 SQL migrations (`0001_initial.sql` through `0053_spells.sql`; `hearth::SUBSTRATE_SCHEMA_VERSION` and `installer/dependencies.json` pin `51`).
- **One Rust workspace** owns the Host, AKASHA, Vault, Origami, Summoning, Protocol, Hearth, the installer/CLI, the OMP keeper, and the Pulse desktop window ([`Cargo.toml`](./Cargo.toml)).

## Pick a door

| You want to… | Start here |
|---|---|
| Hear why I actually built this | [The House](./HOUSE.md) |
| Read the plain-language concept map | [Explaining The Athanor](./docs/EXPLAINING_THE_ATHANOR.md) |
| Read the adversarial architectural thesis | [For latent-space explorers](./docs/FOR_EXPLORERS.md) |
| Install or deploy a release | [Install](./INSTALL.md) |
| Use rooms, organs, Spells, and Pulse every day | [Usage](./USAGE.md) |
| Write a room identity contract | [Identity guide](./IDENTITY_GUIDE.md) |
| See how the processes actually fit together | [Architecture, as built](./docs/ARCHITECTURE.md) |
| Read the Spell reliability and proof contract | [Spells](./docs/SPELLS.md) |
| Know what this cannot do yet (no sales pitch) | [Limitations](./docs/LIMITATIONS.md) |
| See what is built and what comes next | [Roadmap](./docs/ROADMAP.md) |
| Check the trust boundary | [Security](./docs/SECURITY.md) |
| Look up a House word | [Vocabulary](./docs/VOCABULARY.md) |
| Read the real measurements and proofs | [Evidence](./docs/EVIDENCE.md) |
| Inspect open defects | [Bugs](./BUGS.md) |

## What actually runs

One Rust Host process serves every active room of the House on a single loopback listener, routing each room under `/room/<room>` (`crates/host/src/house.rs`). It refuses any non-loopback bind (`crates/host/src/config.rs`). One bearer token guards the Host (`crates/host/src/server.rs`)—that token proves local reach, not person-level login.

Rooms are live records, not baked-in config. The Host reads active rooms from PostgreSQL table `spirits` (`RoomSource::Spirits`) and follows `NOTIFY athanor_spirits` (`crates/host/src/house.rs`, `substrate/migrations/0051_spirits.sql`). Run `athanor summon`, `retire`, `rename`, `move`, or `spirits` while the Host is up; you do not restart the House to change who lives in it.

### Harnesses and adapters

- **`adapters/omp`**: registers 64 OMP tools (63 House tools via `registerSolarisaelTools` plus `worker_notebook`) and slash commands (`adapters/omp/house-proof/tools.ts`, `restart-door.ts`, `worker-lifecycle.ts`, `index.ts`). House calls speak Host API 3; `kitten_lineage_status` stays local.
- **`adapters/core`**: shared TypeScript runtime for Host environment discovery, room session bootstrap, state storage, model-honesty auditing, and Spell grading.
- **`adapters/house-mcp`**: stdio MCP server exposing 50 House tools from `registerSolarisaelTools` to any MCP harness, skipping 13 OMP-only tools (`adapters/house-mcp/src/server.ts`).
- **`adapters/antigravity`**: Level 2 lifecycle hooks (`SessionStart`, `PreInvocation`, `Stop`) and idempotent room wiring (`adapters/antigravity/src/wire-room.ts`) for Google Antigravity.
- **`adapters/workspace-search`**: optional local repository search adapter.

The Host starts one OMP keeper per `autoStart` entry in `harnesses.json` (`crates/omp-keeper/src/keeper.rs`), and the harness config parser refuses the retired `driver` field (`crates/athanor-install/src/harness/config.rs`). On Windows, the service supervisor runs packaged PostgreSQL and NATS with JetStream (`crates/athanor-install/src/supervisor.rs`).

### What has landed

- **Spells (`#44`)**: Git-owned workflow specs, PostgreSQL tables (`0053_spells.sql`), deterministic proof checkers, and a Bend 2.0.41 / Lean v4.34.0 proved gatekeeper tracking portable tier chains, cast receipts, and eval scorecards ([`docs/SPELLS.md`](./docs/SPELLS.md)).
- **Dynamic Spirits**: PostgreSQL `spirits` (`0051_spirits.sql`) and `athanor` CLI commands open, rebuild, rename, or retire rooms live.
- **Operator Canon**: Named entities support `subject` and `scope` on the operator axis (`0048_operator_canon.sql`), plus standing operator cards in Presence.
- **Amendments and threads**: `amend_memories`, `remember` with `amends`, `thread_memories`, and `unthread_memories` update lived history without erasing what came before (`0046_thread_membership_archive.sql`, `0047_memory_amendments.sql`).
- **Orihon live folding**: Append-only room books and background tree folding give long sessions bounded views with exact zoom-to-source recovery (`0037_orihon.sql` through `0041_orihon_live.sql`).
- **Durable chat checkpoints**: Atomic room-local checkpoints keep the bounded chat ring and drafts intact across Host restarts (`crates/host/src/chat.rs`).

### Pulse

Pulse (`gui-prototype/`) is the House's web operator surface. It reads live room state, sends operator chat, writes operator-authored memories and paper boats through `/live/continuity/write`, and runs confirmed session controls. Lessons, Hallways, and Docket stay read-only in Pulse. The loopback proxy admits only routes listed in `gui-prototype/live-routes.json`, checks `Origin` and `Host`, and never puts the Host bearer token in the browser.

Start Pulse from the repository root:

```powershell
bun gui-prototype/serve.ts
```

The proxy binds `127.0.0.1:4175`. `PULSE_ROOM` sets the default room (`kodo`), and `X-Athanor-Room` switches between any configured rooms. `gui-desktop` wraps the same surface as a desktop window (`athanor-pulse`). Read [Architecture § Pulse and UI surfaces](./docs/ARCHITECTURE.md#6-pulse-and-ui-surfaces) for the full contract.

## Vault and AKASHA

Two retrieval profiles, two distinct authorities:

- **Vault (`crates/vault`)** runs without PostgreSQL, embeddings, or a GPU. It searches Markdown, JSON, JSONL, and plain text across configured roots with BM25F and direct-content lanes, keeping exact source attribution.
- **AKASHA (`crates/akasha`)** adds PostgreSQL authority for canon, memories, typed lessons, GIGA candidates, Docket, Insula, Orihon, spellbooks, spirits, and Spells. The Windows release bundles PostgreSQL `18.4-2`, `pgvector 0.8.6`, and NATS `2.14.4` (`installer/dependencies.json`). Read [Retrieval](./docs/RETRIEVAL.md), [Lessons](./docs/LESSONS.md), and [Hippocampus](./docs/HIPPOCAMPUS.md) for the rules.

An adapter recognizes a folder as a room when it contains `.athanor-room.json`, `active_spirit.md`, or `.omp/runtime/athanor-house-state.json` (`adapters/omp/house-proof/room.ts`).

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

Read [Install](./INSTALL.md) for checksum checks, local deploys, Linux setup, upgrades, rollback, uninstall, and purge, and [Architecture § Installed layout](./docs/ARCHITECTURE.md#7-installed-layout) for exact paths.

## Components

Everything lives in [`solarisael/the-athanor`](https://github.com/solarisael/the-athanor).

| Component | Owns |
|---|---|
| `crates/hearth` | Provider-neutral domain types and `SUBSTRATE_SCHEMA_VERSION` (`51`). |
| `crates/protocol` | Wire contracts, `HOST_API_VERSION` (`3`), commands, events, chat, and Presence types. |
| `crates/summoning` | Presence frames, Anamnesis requests, and paper boat types. |
| `crates/host` | Multi-room authenticated Host (`athanor-host`), `RoomSource::Spirits`, chat checkpoints, snapshots, and deltas. |
| `crates/akasha` | PostgreSQL authority (`athanor-substrate`): canon, memories, lessons, GIGA, Docket, Insula, Orihon, spirits, spellbooks, and Spells. |
| `crates/origami` | Paper boats, cranes, Hallways, Orihon live trees, and NATS delivery loops. |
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
