# Limitations

Status: current. Verified against source at commit `cf940f2` (2026-12-23).
The Host runs API version `3` (`HOST_API_VERSION = 3`) with 53 SQL migrations (`0001` through `0053_spells.sql`; `hearth::SUBSTRATE_SCHEMA_VERSION = 51`).
Each limit names the code that imposes it.
Runtime ownership lives in [Architecture](./ARCHITECTURE.md).
Planned work lives in [Roadmap](./ROADMAP.md).

## 1. Supported install

- The supported installer target is Windows 11 x64 with OMP as the bundled harness. The release manifest requires `windows-x64` (`crates/athanor-install/src/manifest.rs`). The release workflow runs two jobs: `windows-x64` builds the installer, and `linux-x64` builds a Linux Host archive without an installer (`.github/workflows/release.yml`).
- Windows installation requires Administrator privileges (`installer/athanor.iss`).
- The Windows installer bundles PostgreSQL 18.4-2, pgvector 0.8.6, and NATS 2.14.4 (`installer/dependencies.json`). It needs no WSL, Python, Bun, Cargo, or Rust at run time.
- The installer does not bundle Pulse. `scripts/install-pulse.ps1` builds and places `pulse.exe` separately.
- The product version is `0.7.2.1` (`package.json`). Older labels such as `0.9.6` and `1.0.0-rc.3` are history.

## 2. Other platforms and harnesses

| Target | State |
|---|---|
| Windows 11 x64 | installer target and reference workstation |
| Windows 10 x64 | installer target, not separately re-proved |
| Linux x64 | Host, substrate, keeper, and adapters run in source and CI (`rust-linux`, `house-mcp`, `adapter-core`); release CI ships a Host archive without an installer |
| macOS | unsupported |
| Non-OMP harnesses | source-supported through `adapters/house-mcp` (50 stdio MCP tools), `adapters/antigravity` (hooks and room wiring), and shared `adapters/core`; not bundled in the Windows installer |

In `harnesses.json`, the legacy `driver` field is rejected by name (`crates/athanor-install/src/harness/config.rs:44-45`).
That refusal exists because `athanor keeper` replaced the old in-Host supervision driver, not to block non-OMP harnesses.
Non-OMP harnesses connect directly to the Host through `adapters/house-mcp` and `adapters/antigravity` without registering a `driver`.

## 3. Linux today

- `athanor` with no arguments starts the Host for every active room on one port. It does not start PostgreSQL or NATS; the system service manager (such as systemd) starts them first (`crates/athanor-install/src/service.rs:365-418`).
- `athanor` polls PostgreSQL and NATS loopback ports for up to 90 seconds. `SIGINT` or `SIGTERM` stops the Host cleanly (`crates/athanor-install/src/app.rs`).
- `athanor` resolves Linux roots from the executable directory and `$XDG_STATE_HOME/athanor` (else `$HOME/.local/state/athanor`), unless both `ATHANOR_PROGRAM_ROOT` and `ATHANOR_DATA_ROOT` are set (`crates/athanor-install/src/layout.rs`).
- `athanor start` expects the Windows service and is not ported to Linux (`crates/athanor-install/src/cli/start.rs`).
- Pulse (`athanor-pulse`) is not proved on Linux and requires desktop system libraries such as `dbus-1`. Default Cargo commands exclude it (`Cargo.toml`).
- The installed OMP loader requires `windows-x64` and `USERPROFILE` (`adapters/omp/installed-loader.ts`). Linux OMP sessions load `adapters/omp/index.ts` directly.
- Fixed Windows paths remain in `gui-prototype/serve.ts` and `gui-leptos-trial/serve.ts`.
- Managed service dispatch, installer flows, ACL hardening, and Inno Setup packaging are Windows-only. Off Windows, ACL hardening returns success without changing permissions (`crates/athanor-install/src/boundaries.rs`).
- The keeper lock does not exclude a second keeper off Windows, and termination reaches only the direct child (`crates/omp-keeper/src/keeper.rs`).

## 4. Identity

- The SQL operator axis (`0035_operator_axis.sql`, `0048_operator_canon.sql`) models `units` (`ltree`) and `operators`. Memory retrieval filters `company`, `up`, and `private` across `units` (`crates/akasha/src/recall/scope.rs`), while canon filters `subject IS NULL`, `company`, or `private` (`crates/akasha/src/canon_scope.rs`; canon `up` and `min_elevation` remain refused in `crates/hearth/src/canon.rs`).
- Per-request human login and person-level authentication remain unbuilt. One bearer token serves every room of a House and proves local reach, not person identity (`crates/host/src/house.rs`, `server.rs`).
- A chat say carries `{room, text, say_id}`. The Host stamps `author_name` from the room's single `operator` (`crates/protocol/src/host.rs`, `crates/host/src/surface.rs`). Two people sharing one room receive the same author name.
- `CommandMeta` carries `sender_room`, `sender_spirit`, and `sender_session`, with no `sender_operator`. `sender_session` stays caller-chosen.
- Pulse has no login. Both proxies inject the shared House bearer for any allowed local caller (`gui-prototype/serve.ts`, `gui-desktop/src/proxy.rs`).
- The OMP boat door names `Sol` unless the room provides `handoff-door.md`.

## 5. Rooms and sessions

- One Host process serves every active room. Pulse selects configured rooms and keeps one room active per page lifecycle.
- Live room management uses `athanor summon`, `athanor retire`, `athanor rename`, `athanor move`, and `athanor spirits`. Each command updates table `spirits` (`0051_spirits.sql`) and notifies the running Host via `NOTIFY athanor_spirits`, requiring no new release or Host restart.
- The Windows installer still refuses an already-installed version (`crates/athanor-install/src/installer.rs`) and never writes `harnesses.json`.
- Bounded chat and draft checkpoints survive Host restart (`crates/host/src/chat.rs`). Corrupt checkpoints refuse room startup.
- Pulse lists registered sessions and forwards bounded session controls, but creating new sessions or selecting arbitrary saved histories stays unavailable.
- Pulse mirrors only chat-born turns. Turns typed directly in the OMP terminal do not enter the chat ring.
- With no logged-in Windows user, only PostgreSQL and NATS run. The Host, keepers, OMP, and Pulse run as user processes.

## 6. Network

- Every listener binds loopback. The Host refuses non-loopback addresses (`crates/host/src/config.rs`), adapters refuse non-loopback Host URLs (`adapters/omp/house-proof/host.ts`), and both Pulse proxies bind `127.0.0.1`.
- No TLS exists inside the House. Remote access requires a separate TLS reverse proxy and external authentication.
- The Pulse proxy guard verifies canonical loopback `Host` and `Origin` headers and rejects cross-site Fetch Metadata. It does not provide operator login or a public-network security policy. The desktop webview has no CSP.
- `GET /health` is unauthenticated and reports `state_hash`, version, `hostApi`, sequence, and Insula health (`crates/host/src/server.rs`).
- WebSocket authentication runs once at upgrade; later frames are not re-authenticated.
- The harness control door uses a per-run random token that is never exported outside the Host process (`crates/athanor-install/src/app.rs`, `harness/control.rs`).

## 7. Doors that need the Host

All House tool operations require a running Host.
Adapters never fall back to spawning substrate children when the Host is absent.
Local lineage diagnostics (`kitten_lineage_status`) and OMP-local hooks remain inside the adapter.

Vault retrieval runs through the Host without PostgreSQL.
AKASHA errors return explicit refusals, and embedding outages degrade cleanly to lexical retrieval.
The generic `OrganCall` door does not make every native write idempotent; unknown write outcomes require reconciliation before retry.

## 8. Known defects and surface gaps

- `POST /room/<room>/athanor/v1/room/state` returns every active presence `session`, `spirit`, and `operator` for the room to any bearer holder (`crates/host/src/surface.rs:134-137`).
- Pulse still lacks Host write contracts for lessons, canon edits, Docket writes, Hallway posts, GIGA review, worker lineage, and typed configuration updates.
- Open runtime and evaluation defects—including Recall latency tails under load, long-session compaction drift, and lesson-trigger error measurement—stay tracked in [BUGS.md](../BUGS.md).

## 9. Retrieval boundary

The House retrieves bounded evidence instead of loading an entire archive into every prompt.
Automatic retrieval is narrower than explicit `recall`, and low-information turns may retrieve nothing.
Semantic proximity signals relevance, never factual authority.
Imported external corpora require an explicit source-precedence policy.

## 10. Context-budget boundary

Each context organ bounds itself independently.
Room identity, tool schemas, paper boat, Anamnesis, lessons, automatic Recall, operator card, thread neighbors, directives, and nudges each use separate rules.
No single turn-level budget coordinator allocates tokens across all of them.

The Athanor has not yet published a controlled baseline proving net input-token savings or task-cost reduction against a no-Athanor run.
Treat net efficiency as an open evaluation question; see [Evidence](./EVIDENCE.md).

## 11. Memory boundary

Durable memory is deliberate by default, not indiscriminate transcript capture.
Events belong in memories, transferable rules in coding lessons, and project rules in project lessons.
Secrets belong in a secret manager, never in memory.
Corrections, supersession, and memory amendments make mistakes repairable, but they do not replace human judgment.

## 12. Identity boundary

The House preserves and loads an identity contract.
It does not prove metaphysical identity, consciousness, or behavioral equivalence across model providers.
Identity prose is co-authored; the installer never manufactures a personality on the operator's behalf.

## 13. Provider boundary

A local House does not make a hosted model provider local.
Selected context sent to a hosted model remains subject to that provider's terms and rate limits.
Local embeddings keep archive vectorization off hosted APIs, but retrieved passages still enter the active model prompt.

## 14. Organizational boundary

The SQL operator axis (`0035_operator_axis.sql`, `0048_operator_canon.sql`) enforces pre-retrieval SQL visibility across `units` (`ltree`) and `up` for memories (`crates/akasha/src/recall/scope.rs`) and `company`/`private` visibility for canon (`crates/akasha/src/canon_scope.rs`).
It is not yet a complete multi-tenant enterprise authorization system, and `up`/`min_elevation` canon scoping remains unenabled.

Per-request human login, tenant isolation, role-based access control, key hierarchy, source-connector ACLs, retention policies, and cross-House federation remain unbuilt.
Do not expose a company's multi-user private corpus behind the single House bearer until those controls ship and pass verification.
See [OMEGA](./ROADMAP.md#omega-organization-layer).

## 15. Non-goals

The Athanor does not replace Git, secret managers, object storage, or external editors such as Obsidian.
It also does not replace the AI harness or human judgment over consequential writes.
The House coordinates continuity and retrieval across them.
