# The Athanor Security and Privacy

Status: current. Verified against the code at commit `cf940f2`. Each current-state sentence names the code that decides it. Policy sections tell operators and agents what to do. The process map is in [`ARCHITECTURE.md`](./ARCHITECTURE.md). The same limits, seen as limits, are in [`LIMITATIONS.md`](./LIMITATIONS.md).

Warning: Do not expose any Athanor port to a network. Sections 4 to 7 give the reasons.

## 1. Secrets policy

Never store these in a room, memory, lesson, paper boat, repository, or public evaluation artifact:

- API keys;
- access tokens;
- database passwords;
- private keys;
- session cookies;
- recovery codes;
- raw credential exports.

Keep your own credentials in a platform credential store or a secret manager. The product keeps its own secrets in files and in the environment; section 3 names each place.

## 2. Consent before installation

The installing agent must explain the change and get the operator's choice before it:

- requests elevation;
- installs global software;
- changes a system service;
- deletes or overwrites data;
- moves an existing room;
- changes model-provider authentication;
- imports a private archive;
- connects an external database.

What the installer does today:

- On Windows, the GUI installer requires Administrator (`installer/athanor.iss:17`).
- It creates the Windows service `SolarisaelAthanor` with automatic start through `sc.exe` (`crates/athanor-install/src/installer.rs:451-456`; `boundaries.rs:454-556`).
- It writes a room-state file only when the file is missing (`installer.rs:358-392`).
- It edits the OMP `config.yml` in place to add the loader. Uninstall removes that entry (`installer.rs:1503-1507,1185-1214`).
- It backs up the database before an upgrade and on a first external install (`installer.rs:396-399,438-440`).
- Uninstall keeps the data root unless the operator runs `purge --confirm-data-loss` (`installer.rs:1185-1225`).
- `databaseMode` is `managed` or `external`. The external URL is stored in the secrets file (`installer.rs:226-230,1356-1407`).
- Install output prints structured JSON results (`crates/athanor-install/src/cli/manage.rs:90-131`).
- On Linux, `substrate/deploy-local.sh` updates a provisioned user `systemd` unit (`athanor.service` by default, overrideable with `ATHANOR_DEPLOY_UNIT`) without Administrator elevation (`substrate/deploy-local.sh:10-15,121-155,201-244`).
- `substrate/deploy-local.ps1` names WSL in its refusal message, but checks only `$IsWindows` (`substrate/deploy-local.ps1:59-61`).

## 3. Where the product keeps its secrets

On Windows, `D` is `%ProgramData%/Solarisael/Athanor` (`crates/athanor-install/src/layout.rs:4,31-58`).

| Place | Contents | Protection |
|---|---|---|
| `D/secrets/runtime-secrets.json` | `hostToken`, `postgresPassword`, `hostNatsAuth`, `akashaNatsAuth` (32 random bytes each), plus `externalDatabaseUrl` (`installer.rs:1383-1429`) | Inheritance removed; full control for SYSTEM and Administrators only (`boundaries.rs:353-381`). Applied to `D`, the folder, the file, and `nats-server.conf` (`installer.rs:356,1387,1425-1431`) |
| `%USERPROFILE%/.omp/agent/athanor/client.json` | A copy of `hostToken`, plus `houseId`, `stateRoot`, `hostUrl`, `defaultRoom`, `rooms`, beside `athanor-nats-auth.json` (`installer.rs:1447-1501`) | An ACL for the operator user on the folder and files (`installer.rs:1478-1501`; `boundaries.rs:383-436`) |
| `ATHANOR_HOST_TOKEN` in the OMP environment | The bearer. The loader sets it when the variable is empty (`adapters/omp/installed-loader.ts:579-583,661-669`) | None. The adapter sends it as `Authorization: Bearer` (`adapters/omp/house-proof/host.ts:323`) |
| Native Host configuration | Database and broker credentials remain in native execution. OMP does not forward its environment to substrate children. | Native configuration and existing secret ACLs |
| The Docket write capability | `ATHANOR_ROOM_CAPABILITY` wins, else `<roomDir>/.omp/runtime/room-capability` (`adapters/omp/house-proof/room.ts:199-209`; `constants.ts:25`) | Verified in constant time by SHA-256 against `docket.room_capabilities` (`operation_class = 'docket_write'`, `crates/akasha/src/docket/capability.rs:7-29`); never logged or returned in receipts |

Both Pulse proxies read `hostToken` from the secrets file (`gui-prototype/serve.ts:30`; `gui-desktop/src/main.rs:97-100`).

Native judgments can receive an approved provider credential through the authenticated loopback connection.
The credential remains transient and does not enter context caches or receipts.
The installed Host broker identity can publish Hallway pointers.
The exact subject permission is `athanor.hallway.room.>`.
Existing restrictions on unrelated subjects remain unchanged.

Vault scans filter secret-bearing files (`crates/vault/src/ignore.rs:86-138`).
The scanner skips `.env`, `.env.*`, `.pem`, `.key`, `.p12`, `.pfx`, `.keystore`, and lockfiles.
It also skips filenames whose dot, hyphen, or underscore segments include `secret`, `secrets`, `credential`, or `credentials`.
It honors each root's top-level `.gitignore` and never follows symlinks.

Warning: Off Windows, both Windows ACL functions in `boundaries.rs` do nothing and report success (`boundaries.rs:377-380,431-435`).

## 4. Network

- Every listener binds loopback. The Host refuses a non-loopback bind (`crates/host/src/config.rs:93-105`). The production builder sets `127.0.0.1` (`crates/athanor-install/src/app.rs:75-86`).
- PostgreSQL listens on loopback and NATS binds loopback (`crates/athanor-install/src/supervisor.rs:444-465`; `service.rs:53,384`).
- The adapter refuses a Host URL that is not `ws:` on `127.0.0.1`, `localhost`, or `::1` (`adapters/omp/house-proof/host.ts:163,177-185`).
- Both Pulse proxies bind `127.0.0.1` (`gui-prototype/serve.ts:41-42`; `gui-desktop/src/main.rs:117-120`).
- No TLS exists. `server.rs` has no TLS code (`crates/host/src/server.rs:286-295`). The adapter accepts only `ws:` (`host.ts:177`). The proxies forward plain HTTP (`gui-desktop/src/proxy.rs:59,205`; `gui-prototype/serve.ts:104`).
- `GET /health` needs no bearer. It returns `status`, `schema_version`, `hostApi`, `websocket_path`, `projection_id`, `version`, `sequence`, `state_hash`, `akasha_delivery`, and `insula` (`crates/host/src/server.rs:288,304-319`).
- The harness control door uses a random per-run loopback capability token that is never exported (`crates/athanor-install/src/harness/control.rs:29-36,111`).

A public door still needs TLS, operator authentication, and an approved origin policy. See section 7.

## 5. Host authentication

- One bearer serves the whole House. Every room shares it (`crates/host/src/house.rs:459-495`; `crates/host/src/config.rs:79-91`). It comes from `hostToken` (`crates/athanor-install/src/app.rs:75-86`).
- The WebSocket upgrade checks the `Authorization: Bearer` header in constant time (`crates/host/src/server.rs:321-363`). Frames are not re-authenticated after the upgrade (`server.rs:401-483`).
- Every HTTP door except `/health` checks the bearer on each request:
  - `GET /room/<room>/spirits` checks the bearer before listing rooms (`crates/host/src/house.rs:598-600,647-649`).
  - Portable session routes (`POST /room/<room>/session`) check the bearer and cap bodies at 2 MiB (`crates/host/src/portable.rs:40-41,559-578`).
  - Panel doors check the bearer, refuse query strings, and cap bodies at 64 KiB (`crates/host/src/panel.rs:45,148-158,213-222`).
  - Surface doors mount behind the same bearer guard (`crates/host/src/surface.rs:34-45`; `server.rs:293`).
  - Insula doors cap bodies at 512 KiB (`crates/host/src/insula.rs:42,266-281`).
- The bearer proves reach, not person identity. `validate_command` compares the claimed House, room, spirit, scope, and recipient with configuration values (`crates/host/src/server.rs:2562-2633`).
- `sender_session` is caller-chosen, free-form, and at most 256 bytes (`server.rs:2618-2625`).
- `Subscribe` and `PaperBoatReceiptSubscribe` pass with an all-blank binding (`server.rs:2593-2607`).
- The Host sends Recall deltas, paper boat receipts, and chat deltas to subscribed sockets (`server.rs:401-483`).
- The Host sends a Hallway inbox projection only in reply to a request (`server.rs:842`).
- Knock claim and settle also require Knock autonomy and compare sender room and spirit with the room's identity (`crates/host/src/server.rs:1750-1782`).
- `room/state` returns every presence `session`, `spirit`, and `operator` to any bearer holder (`crates/host/src/surface.rs:113-155`).

## 6. Identity

- No human login or person-level authentication exists.
- The Host configuration carries an optional `HostConfig.operator` key (`crates/host/src/config.rs:139`). The Host stamps that configured operator onto `Recall`, `CanonRead`, `CanonWrite`, `EntityResolve`, and memory writes (`crates/host/src/organ/mod.rs:409-419`). Any caller holding the shared bearer acts as that room's configured operator.
- Chat stamps its display author from the room file's single `operator` (`crates/host/src/server.rs:937-949,1070`; `crates/host/src/surface.rs:93`). Two people sharing one room receive the same display name.
- Room-state display names remain self-asserted: `set_room_state` updates `operator` and `embodiedSpirit` in room state (`adapters/omp/house-proof/tools.ts:1050-1065`).
- Hallway tools carry no separate user credential (`adapters/omp/house-proof/tools.ts:2073-2245`). The Host binds `room`, `spirit`, and `session` from its authenticated room binding before calling AKASHA (`crates/host/src/organ/mod.rs:394-401`).
- `LogConversation` enforces its filesystem boundary: `resolve_room_dir` (`crates/host/src/server.rs:2244-2270`) canonicalizes any supplied `room_dir` and refuses mismatches against the Host's configured `room_dir`.
- `LogConversation` still takes the display `operator` label for transcript entries from the wire (`crates/host/src/server.rs:2441`).

## 7. Pulse proxies

Both Pulse proxies (`gui-desktop/src/proxy.rs:240-260` and `gui-prototype/serve.ts:44-56`) enforce this loopback guard before route handling or bearer forwarding:

- `Host` must equal `127.0.0.1:<listening-port>`.
- Any supplied `Origin` must equal `http://127.0.0.1:<listening-port>`.
- Requests other than `GET` or `HEAD` require that `Origin`.
- Cross-site Fetch Metadata (`Sec-Fetch-Site: cross-site`) is refused. Refused requests receive HTTP 403 before forwarding or local repair.
- Navigation without an `Origin` header remains available at the canonical loopback URL.
- These checks prevent browser cross-origin requests. They do not authenticate native clients, which can forge headers.
- Permitted live calls receive the Host bearer server-side. The page never holds it.

Route allowlists and local controls:

- Both proxies share `gui-prototype/live-routes.json`. The allowlist covers chat, records, health, Insula, Docket, Hallway, timelines, room state, `/live/continuity/{status,write}`, and `/live/session`.
- `/live/session` forwards only `status`, `command`, and `commandStatus` (`gui-desktop/src/proxy.rs:169-174`; `gui-prototype/serve.ts:91-93`).
- Local routes expose `/local/rooms`, `/local/repair/status`, and `/local/repair/start` (`gui-desktop/src/proxy.rs:265-282`). `gui-prototype/serve.ts:58-76` serves `/local/rooms` and returns HTTP 501 for repair routes.
- On Windows, `/local/repair/start` with `{"service":true}` invokes `ShellExecuteExW` with `runas` for UAC service elevation (`gui-desktop/src/proxy.rs:331-395`). Off Windows, elevated service start is refused.
- Both proxies validate `X-Athanor-Room` against configured room keys. `gui-desktop/src/proxy.rs:133-151` rejects repeated `X-Athanor-Room` headers with HTTP 403 (`get_all`). `gui-prototype/serve.ts:81` reads `request.headers.get("x-athanor-room")`, which joins duplicates before the room-list check instead of inspecting `getAll`.
- Session controls require an explicit target and confirmation. The shared bearer still does not establish person-level identity.
- The desktop webview has no CSP (`gui-desktop/tauri.conf.json:8`). Its one capability grants no IPC commands (`gui-desktop/capabilities/default.json:1-6`).
- Nothing in those files restricts where the window can navigate (`gui-desktop/tauri.conf.json:5-10`; `gui-desktop/src/main.rs:134-146`).

## 8. Rooms

- Each room runs as its own `server::Host` inside one process (`crates/host/src/house.rs:459-495`). `validate_command` requires `sender_room` to equal the configured room (`crates/host/src/server.rs:2619`). Chat also checks the payload room (`crates/host/src/server.rs:1058-1067`).
- The Host requires a safe room key that matches the room-state file (`crates/host/src/config.rs:176-178`; `crates/host/src/store.rs:67-79`). The adapter enforces the same room-key pattern (`adapters/omp/house-proof/room.ts:24-28`).
- An unrecognized working directory with no `/spirit` attachment has no fallback room: `roomContext` returns `null` and `requireRoomContext` throws `NoHomeAttached` (`adapters/omp/house-proof/room.ts:154-184`).
- Pulse defaults to room `kodo` when `PULSE_ROOM` or `--room` is unset (`gui-prototype/serve.ts:31`; `gui-desktop/src/main.rs:19-20`). The room must appear in `runtime.json` (`serve.ts:35-38`; `main.rs:94-96`).

## 9. NATS delivery

- NATS runs today. On Windows, the service starts `nats-server` on loopback (`crates/athanor-install/src/supervisor.rs:460-465`). The production builder sets the NATS URL (`crates/athanor-install/src/app.rs:75-86`).
- The Host runs a NATS `DeliveryService` task (`crates/host/src/house.rs:298`). It consumes Hallway delivery over NATS and checks `from_room` (`crates/host/src/server.rs:3031`).

## 10. The service

- On Windows, the service `SolarisaelAthanor` runs PostgreSQL (in managed mode) and NATS (`crates/athanor-install/src/service.rs`; `supervisor.rs:444-465`). `sc.exe create` sets `binPath`, `start= auto`, and `DisplayName` with no custom service account (`boundaries.rs:454-556`).
- On Linux, `substrate/deploy-local.sh` manages a provisioned `systemd` user unit under the operator's session (`substrate/deploy-local.sh:10-15,121-155,201-244`). It defaults to `athanor.service` and accepts `ATHANOR_DEPLOY_UNIT`.
- The Host, the keepers, OMP, and Pulse run as user processes (`crates/athanor-install/src/cli/start.rs:132-170`).

## 11. Model and embedding providers

Local storage does not make a hosted model private. Review the provider's data handling before you send private room material.

When you use a hosted embedding endpoint, treat every embedded document as data sent to that provider. Provider portability does not override provider terms, logging, policy, rate limits, or outages.

Worker lanes fix their model role (`crates/host/src/routing.rs:99-158`). `house_model_default` changes the harness model through `pi.setModel` (`adapters/omp/house-proof/tools.ts:1743-1748`).

## 12. Memory and lesson writes

Write durable memory deliberately. Before you record sensitive personal or company material, consider:

- whether the detail is necessary for continuity;
- which room or project owns it;
- whether it should be shared;
- whether a source document is a better authority;
- how it can be corrected, superseded, archived, exported, or deleted.

A memory records an event or realization. A lesson records a reusable rule. Do not convert an entire private transcript into lessons automatically.

## 13. Destructive operations

- `delete_lesson` (`adapters/omp/house-proof/tools.ts:950-975`, `crates/akasha/src/lesson/registry/mutation/delete.rs:1-115`) deletes at most one lesson inside a transaction. It requires an allowlisted `kind` (`coding-lesson`, `project-lesson`, `writing-lesson`, or `design-lesson`), a positive numeric `id`, and an exact non-empty `expectedTitle`. For coding lessons, it also enforces `scope = 'house' OR scope = <room>`. Broad deletion is refused.
- Docket writes (`quest_post`, `quest_claim`, `quest_report`, clock transitions) require a room-scoped capability verified in constant time by SHA-256 against `docket.room_capabilities` (`crates/akasha/src/docket/capability.rs:7-29`).

Room and memory deletion need explicit operator intent and a clear statement of the affected scope. Keep the room when you remove an adapter or a bundle. Back up AKASHA before migrations, bulk imports, retention changes, or destructive maintenance.

## 14. Public evidence and demonstrations

Public artifacts exclude private records and server configuration. Browser-local interface preferences remain permitted. Never publish:

- raw private turns;
- memory titles;
- source paths;
- retrieved excerpts;
- people or entity names;
- room or thread identifiers;
- private retrieval diagnostics;
- screenshots containing account names, home paths, notifications, or credentials.

Public demonstrations use a sterile demo House with synthetic rooms, projects, decisions, and memories. Record from a clean account or environment. Post-production redaction is defense in depth, not the primary privacy boundary. See [`EVIDENCE.md`](./EVIDENCE.md).

### Public Pages build boundary (`scripts/build-pages.mjs`)

`scripts/build-pages.mjs` guards the public `gui-prototype` specimen with four checks:

1. **Explicit allowlist (`appFiles`, lines 58-65)**: copies only listed browser assets and rejects any unreviewed file under `dist/pages/app/` (lines 499-505).
2. **Name substitution and regex scan (`checkPublicContent`, lines 66-67, 89-92, 488-493)**: substitutes private house names. The build fails if any app asset matches banned names, local paths, database URLs, keys, or bearer tokens.
3. **`fetch` stub (`publicScript`, lines 70-87)**: injects a throwing `fetch` stub into any script calling `fetch(` so the public specimen never contacts a Host.
4. **Asset containment and symlink checks (`checkAppAssets`, lines 94-127, 463-467)**: refuses dynamic `import()`, computed asset URLs, non-local module imports, paths escaping `dist/pages/`, and symbolic links.

Warning: `checkPublicContent` scans only the `gui-prototype` app assets (`publicApp`, lines 488-493). It does **not** scan the published Markdown documentation pages built by `buildDocumentation`. Authors and reviewers must keep private names, paths, and credentials out of repository Markdown before publishing.

## 15. Planned boundaries

These are design intent, not current behavior. [`ROADMAP.md`](./ROADMAP.md) holds each one.

- Delivery and execution: a PostgreSQL outbox, ID-only NATS messages, and independently bound model, target, and session for headless room work.
- Synthesis and self-improvement: separate trusted checkers, capability-free WASM modules, and no proposal that approves, publishes, or installs itself.
- Companions: scope-bounded grants for child rooms, and consented, lineage-tracked training that cannot activate its own weights.
- Marketplace: inert packages until signature, provenance, permission, sandbox, revocation, and local activation checks pass.
- Enterprise: tenant, team, and private scopes, with authorization before ranking, encrypted transport, and audited administration.

Do not treat the current House as a substitute for enterprise controls. It has one shared bearer, no human login, and no TLS (`crates/host/src/house.rs:459-495`; `crates/host/src/config.rs:79-91`; `server.rs:2562-2633`; `adapters/omp/house-proof/host.ts:177`).

## 16. Vulnerability reports

Report security defects privately to the repository owner before you publish exploit details or private-data exposure. Include the affected component, the release version, and the API version. Add a minimal synthetic reproduction, the expected boundary, the observed result, and whether private data was exposed.

Do not attach real room data to a report. Check [`BUGS.md`](../BUGS.md) before you report a defect.
