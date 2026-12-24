# Install The Athanor

The release workflow (`.github/workflows/release.yml`) publishes two platform packages with SHA-256 checksums:

```text
The-Athanor-<version>-windows-x64.exe
The-Athanor-<version>-windows-x64.exe.sha256
The-Athanor-<version>-linux-x64.tar.gz
The-Athanor-<version>-linux-x64.tar.gz.sha256
```

Windows x64 ships an Inno Setup native installer (`installer/athanor.iss`).
Linux x64 ships a Host release archive (`installer/build-linux-host-release.sh`) and a local systemd user deployment script (`substrate/deploy-local.sh`).
Read [Limitations § Supported install](./docs/LIMITATIONS.md#1-supported-install) and [Architecture](./docs/ARCHITECTURE.md) for platform boundaries and process roles.

## Versions and compatibility

- Product source version: `0.7.2.1` ([`package.json`](./package.json)).
- OMP adapter component version: `0.10.0` ([`adapters/omp/package.json`](./adapters/omp/package.json)).
- Wire protocol: `HOST_API_VERSION = 3` (`crates/protocol/src/host.rs`), `substrateApi = 1`, `deliveryApi = 2` (`installer/dependencies.json`).
- Database migrations: 53 SQL files (`0001_initial.sql` through `0053_spells.sql`), with `hearth::SUBSTRATE_SCHEMA_VERSION` and `installer/dependencies.json` pinned at `51`.

Local Windows builds add a timestamp and source revision to the product version.
Read `current.json` and the OMP adapter pointer for the active installed versions.

## What the runtime needs

The Windows installer bundles PostgreSQL 18.4-2, pgvector 0.8.6, and NATS Server 2.14.4 (`installer/dependencies.json`).
The Windows runtime needs no WSL, Python, Cargo, Rust toolchain, or separate database or broker (`installer/build-native-release.ps1`).
PowerShell, MSVC, Cargo, and Inno Setup are build-time tools only (`.github/workflows/release.yml`).

The native Windows build compiles `athanor-install`, `akasha`, and `host`; it omits the GUI (`installer/build-native-release.ps1`).
You need Bun only if you run web Pulse (`gui-prototype/serve.ts`), `adapters/house-mcp`, or `adapters/antigravity`.
The desktop Pulse window (`athanor-pulse`) builds separately (`scripts/install-pulse.ps1`).

## Authenticated broker and Host API 3 rollout

Delivery API 2 enforces authenticated NATS clients with separate Host and AKASHA credentials.
Host API 3 requires matching native and OMP adapter components.

> **Warning:** An older Host closes the OMP sessions it owns during shutdown. Close those sessions before stopping a pre-cutover Host.

> **Warning:** A Delivery API 2 installer refuses installation or rollback to an unauthenticated Delivery API 1 release. Normal rollback requires another Delivery API 2 generation.

Use the two-stage local deployment procedure below on Windows.
Prepare from a verified source checkout.
Do not prepare an older checkout over installed fixes.

1. Stop the House Host when the deployment driver asks you to.
   OMP sessions can stay open; see [OMP sessions during installation](#omp-sessions-during-installation).
2. Let the installer write `secrets/nats-server.conf` and preserve credentials across later updates.
3. Start the matching Host after installation.
   The loader refuses an older running Host whose `hostApi` does not match the selected adapter.

## Local Windows deployment in two stages

Run `athanor deploy help` to view the commands and downtime rules.
The CLI wraps the guarded PowerShell driver (`substrate/deploy-local.ps1`).

Preparation keeps the Host and OMP sessions open.
It runs workspace and adapter tests, builds the payload, verifies its files, and writes `prepared-release.json` beside `payload/`.
The script uses one Cargo build job unless `CARGO_BUILD_JOBS` is set.

1. Run preparation from the source checkout:

   ```powershell
   athanor deploy prepare
   ```

   Keep the receipt and its adjacent `payload/` directory together.
   Do not edit files inside `payload/`.
   `--skip-tests` records a skipped test gate, not a passed gate.

2. Stop the House Host when prompted, then install from an elevated PowerShell 7 terminal:

   ```powershell
   athanor deploy install '<printed receipt path>'
   ```

   Pass `--source DIR` to select a source checkout explicitly.
   Installation verifies the receipt and every payload file before touching the live runtime.
   It installs the native release and adapter from that payload, runs backups and migrations, and runs Doctor and health checks.
   Start the Host after installation finishes.

With no arguments, `substrate/deploy-local.ps1` finds the newest preparation matching `HEAD` (or prepares one) and installs it.
Use `-PreparedRelease` to install a specific preparation.
Do not combine `-PreparedRelease` with preparation options.

### OMP sessions during installation

OMP sessions can stay open during installation.
The driver writes `<operator state root>/cutover/cutover.json` before installing and removes it after health verification (or on failure).

While the marker exists:

- Each keeper stops its substrate child and starts no new child while its OMP child keeps running.
- Each keeper writes `keeper-<pid>.json` beside the marker. The driver waits up to 15 seconds for acknowledgements and refuses silent keepers.
- A pre-cutover keeper does not pause. Quit its OMP session and run installation again.
- Open OMP sessions disconnect from the Host. Ordinary chat continues, while Orihon refuses fold turns until the Host returns.

Start the Host after installation.
Each open session reconnects automatically when the installed adapter stays compatible with its loaded adapter.
The loader refreshes the Host credential and address it supplied while keeping explicit operator overrides.
Restart OMP to load new adapter code and tool schemas.

### Bootstrap an older Windows CLI

An older installed CLI lacks `athanor deploy`.
Run the PowerShell driver directly until an update supplies `deploy`:

```powershell
pwsh -NoProfile -File .\substrate\deploy-local.ps1 -PrepareOnly
```

Close the Host and OMP, then run:

```powershell
pwsh -NoProfile -File .\substrate\deploy-local.ps1
```

## Verify and install on Windows

Verify the SHA-256 checksum before elevating.
`.github/workflows/release.yml` writes `<lowercase-hex>  <filename>` in ASCII.

```powershell
$expected = (Get-Content .\The-Athanor-<version>-windows-x64.exe.sha256).Split(' ')[0]
$actual = (Get-FileHash .\The-Athanor-<version>-windows-x64.exe -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actual -ne $expected) { throw "installer checksum mismatch" }
.\The-Athanor-<version>-windows-x64.exe
```

The installer requires Administrator privileges (`installer/athanor.iss`).
Inno Setup copies `bin\athanor.exe` and the stable loader, then runs `athanor.exe install`.
Installation verifies the size and SHA-256 of every staged artifact before writing `current.json`.
It then migrates PostgreSQL, starts the `SolarisaelAthanor` Windows service, and waits for readiness (`crates/athanor-install/src/installer.rs`).

## Linux x64 release and local deployment

Linux has two supported deployment paths: the release Host archive and a local systemd user checkout.

### Linux x64 release archive

`.github/workflows/release.yml` runs `installer/build-linux-host-release.sh` on Ubuntu 22.04 (glibc 2.35 floor) to produce:

```text
The-Athanor-<version>-linux-x64.tar.gz
The-Athanor-<version>-linux-x64.tar.gz.sha256
```

Verify the checksum and inspect the archive before deploying:

```sh
sha256sum -c The-Athanor-<version>-linux-x64.tar.gz.sha256
tar -tzf The-Athanor-<version>-linux-x64.tar.gz
```

The archive root contains three files: `athanor-host`, `athanor-substrate`, and `release-manifest.json` (`format: 1`, `platform: "linux-x64"`, `release`, `hostSha256`, `substrateSha256`).
To build the archive locally on Linux x64 (requires `pwsh` for version-contract validation):

```sh
bash installer/build-linux-host-release.sh 0.7.2.1 dist
```

### Build and deploy a Linux systemd user House

A local Linux House runs three binaries built from the workspace: `athanor`, `athanor-host`, and `athanor-substrate`.

1. Build the release binaries from your development checkout:

   ```sh
   cargo build --locked --release \
     -p athanor-install -p host -p akasha \
     --bin athanor --bin athanor-host --bin athanor-substrate
   ```

   Cargo writes binaries to `target/release` (or `$CARGO_TARGET_DIR/release` if set).
   `athanor-pulse` is excluded from default workspace members (`Cargo.toml`) because Linux builds need desktop system libraries such as `dbus-1`. Build it separately with `cargo build --release -p athanor-pulse`.

2. Deploy into a provisioned systemd user unit with `substrate/deploy-local.sh`.
   Run the script as its own process (never source it) so its `EXIT` trap handles recovery cleanly.

   ```sh
   bash substrate/deploy-local.sh <LIVE_CHECKOUT> <DATA_ROOT> <RELEASE_BIN_DIR>
   ```

   To register an operator in the same cutover, append `--register-operator KEY DISPLAY_NAME UNIT UNIT_NAME`.
   Set `ATHANOR_DEPLOY_UNIT` to target a unit other than `athanor.service`.

The script requires separate source and live checkouts on the same filesystem.
It also requires a provisioned `<DATA_ROOT>/substrate.env`, `<DATA_ROOT>/config/runtime.json`, and a matching systemd user unit (`ExecStart`, `EnvironmentFiles`, `ATHANOR_DATA_ROOT`, and `ATHANOR_PROGRAM_ROOT`).

During cutover, the script runs these steps in order:

1. Acquire `<DATA_ROOT>/deploy.lock` and write the cutover marker.
2. Stop the unit and verify no installed process or listener remains on `hostPort`.
3. Back up the database and run `athanor-substrate migrations`.
4. Atomically swap the binaries and `adapters/omp/`, then start the unit.
5. Verify `/room/<defaultRoom>/health` and `athanor-substrate health`, then list open OMP sessions that need a restart.

### The `athanor` command on Linux

The `athanor` binary lives at `<LIVE_CHECKOUT>/target/release/athanor`.
To invoke it as `athanor`, link it onto your `PATH`:

```sh
ln -s <LIVE_CHECKOUT>/target/release/athanor ~/.local/bin/athanor
```

Without environment overrides, `InstallLayout::from_environment` (`crates/athanor-install/src/layout.rs`) resolves two roots on Linux:

- **Program root**: the directory of the executable file (a symlink does not change it).
- **Data root**: `$XDG_STATE_HOME/athanor`, or `$HOME/.local/state/athanor` when `XDG_STATE_HOME` is unset or relative.

Set `ATHANOR_PROGRAM_ROOT` and `ATHANOR_DATA_ROOT` together if your unit uses custom roots.
The binary refuses one variable without the other.

## Installed topology

On Windows, `P` is `%ProgramFiles%\Solarisael\Athanor` and `D` is `%ProgramData%\Solarisael\Athanor` (`crates/athanor-install/src/layout.rs`).
On Linux, `P` is the binary folder and `D` is `$XDG_STATE_HOME/athanor` (or `$HOME/.local/state/athanor`).
Immutable release code stays separate from mutable data and the OMP adapter component.

```text
P/
  bin/
    athanor.exe                Windows unified CLI
    athanor-omp-loader.ts      stable OMP loader
  current.json                 version, previousVersion, rollbackBackup
  versions/<version>/
    release-manifest.json
    compatibility.json
    bin/                       athanor.exe, athanor-substrate.exe, athanor-omp-loader.ts
    runtime/postgresql/        PostgreSQL 18.4-2 + pgvector 0.8.6
    runtime/nats/              nats-server.exe 2.14.4
    components/omp-keeper/
    components/omp-adapter/
  components/omp-adapter/
    current.json               format, releaseId, previousReleaseId
    versions/<releaseId>/      component-manifest.json and adapter artifacts
D/
  config/runtime.json          House topology and ports
  config/harnesses.json        optional OMP keeper registry (never written by installer)
  secrets/runtime-secrets.json hostToken, postgresPassword, externalDatabaseUrl
  data/postgresql/             managed PostgreSQL data (Windows managed mode)
  data/nats/                   NATS JetStream store
  state/host/<room>/           per-room Host state (for rooms under roomsRoot)
  rooms/<room>/                rooms created by athanor summon or moved by athanor move
  logs/
  backups/
~/.omp/agent/
  config.yml                   OMP config with stable loader entry
  athanor/client.json          client projection with hostToken copy (Windows installer)
<roomDir>/
  .athanor-room.json           room marker
  .omp/runtime/athanor-house-state.json
  .omp/runtime/omp-keeper.json
```

| Path | Role | Source |
|---|---|---|
| `P/bin/`, `P/current.json` | Stable binaries and native release pointer | `crates/athanor-install/src/installer.rs` |
| `P/versions/<version>/` | Verified immutable release payload | `installer/build-native-release.ps1` |
| `D/config/runtime.json` | Ports, `databaseMode`, `schemaVersion`, `houseId`, `roomsRoot`, `operatorStateRoot`, `defaultRoom`, `rooms`, OMP paths | `crates/athanor-install/src/supervisor.rs` |
| `D/config/harnesses.json` | Keeper registry (`ATHANOR_HARNESS_REGISTRY` overrides path; missing means zero harnesses; malformed is refused) | `crates/athanor-install/src/harness/config.rs` |
| `D/secrets/runtime-secrets.json` | `hostToken`, `postgresPassword`, `externalDatabaseUrl`, NATS credentials | `crates/athanor-install/src/installer.rs` |
| `D/rooms/<room>/` | Installed room directories with local `host/` state folder | `crates/athanor-install/src/app.rs` |
| `client.json` | Client projection (`houseId`, `hostToken`, `stateRoot`, `hostUrl`, `defaultRoom`, `rooms`) with operator-user ACL | `crates/athanor-install/src/installer.rs` |

### Adapter pointer and loader

The stable loader reads native `current.json` to build the runtime environment and reads the component pointer to select imports (`adapters/omp/installed-loader.ts`).
The manager verifies the component manifest, release ID, every artifact checksum, and compatibility fields before activation (`crates/athanor-install/src/component.rs`).
The loader repeats those checks before import and refuses any failing adapter.
Both pointers switch atomically, and at least the active and previous releases stay on disk.

### Secrets and access

> **Warning:** The Host bearer token also lives in `client.json` on Windows and in `host.token` under the Linux data root. Protect those files as credentials.

The Windows installer strips inherited ACLs on `D` and `runtime-secrets.json`.
It grants full control to `SYSTEM` and `Administrators`, and grants operator-user ACL on `client.json` (`crates/athanor-install/src/boundaries.rs`, `installer.rs`).
Tokens and passwords come from the OS cryptographic random source.
`NativeRuntimeControl` passes `DATABASE_URL` in child environment variables and does not print it in command output (`crates/athanor-install/src/native_runtime.rs`).

## CLI and binary reference

### `athanor` subcommands

`athanor` (`crates/athanor-install/src/cli/mod.rs`) combines Host runtime, service management, room management, and installer commands in one binary:

| Command | Purpose |
|---|---|
| `athanor` (no arguments) | Run the multi-room Host for this House. |
| `athanor status` | Report installed, running, reachable, and healthy status for each component. |
| `athanor start [--service]` | Start missing components (`--service` starts the Windows service and needs Administrator rights). |
| `athanor keeper <ROOM \| --config FILE>` | Run the OMP keeper for one room. |
| `athanor chat [--room ROOM]` | Talk to a room from the terminal. |
| `athanor summon ROOM SPIRIT --operator NAME` | Add a room to table `spirits` and create `D/rooms/<room>`. The running Host opens it. |
| `athanor retire ROOM` | Retire a room in table `spirits`. The running Host closes it. |
| `athanor rename OLD NEW [--spirit NAME]` | Rename a room that never woke. |
| `athanor move ROOM [--file NAME]... [--offline]` | Move a room from `roomsRoot` into `D/rooms/<room>`. The running Host rebuilds it. |
| `athanor spirits` | List active rooms from table `spirits` as JSON. |
| `athanor launch-session --manifest FILE` | Internal: run a Host-prepared one-use terminal relaunch. |
| `athanor doctor` | Verify pointers, manifests, artifact checksums, adapter compatibility, service, and data root. |
| `athanor deploy <help\|prepare\|install>` | Prepare or install a local Windows release. |
| `athanor install` / `update` | Install or upgrade from a staged manifest directory. |
| `athanor install-omp-adapter --source DIR` | Stage, verify, and activate an OMP adapter component. |
| `athanor rollback-omp-adapter [--release-id ID]` | Roll back the OMP adapter pointer only. |
| `athanor rollback` | Roll back the native release to `previousVersion` and restore its pre-upgrade backup. |
| `athanor uninstall` | Remove the Windows service, binaries, and loader registration while preserving `D`. |
| `athanor purge --confirm-data-loss` | Delete both product binaries and persistent data under `D`. |
| `athanor service` | Windows Service Control Manager entry point. |

### `athanor-host` standalone binary

`athanor-host` (`crates/host/src/bin/athanor-host.rs`) runs a single-room Host outside `athanor` (used by Linux Host archive deployments).

- `athanor-host --version-json`: print `version`, `hostApi`, `schemaVersion`, `os`, and `arch` as JSON.
- `athanor-host --config <absolute JSON file>`: start a single-room Host using `RoomSource::Configured`.

The JSON file accepts `bind`, `houseId`, `room`, `spirit`, `roomDir`, `stateDir`, `bearerTokenFile` (must disallow group/other permissions on Unix), and optional `operator`.
The process reads `DATABASE_URL` and NATS settings from the environment, prints a JSON ready line on stdout, and shuts down cleanly on `SIGINT` or `SIGTERM`.

### `athanor-substrate` subcommands

`athanor-substrate` (`crates/akasha/src/main.rs`) provides database maintenance subcommands (with no arguments, it runs the JSONL protocol loop):

| Subcommand | Purpose |
|---|---|
| `backup --output-dir DIR --keep N` | Write a PostgreSQL dump and manifest, keeping the newest `N` backups. |
| `restore --manifest FILE --confirm-database NAME` | Verify a backup manifest and restore into the named database. |
| `health [--skip-embedding] [--env-file FILE] [--substrate-dir DIR] [--max-backup-age-hours N]` | Check PostgreSQL, schema, NATS, backup freshness, and optional embeddings. |
| `migrations [--env-file FILE]` | Apply SQL migrations and seed starter spellbook pages. |
| `operator-register --key K --display-name N --unit U --unit-name UN [--env-file FILE]` | Register an operator on the operator axis. |
| `semantic-vocabulary-refresh` | Rebuild the shared company-visible semantic vocabulary table. |

## The service, the Host, and dynamic rooms

On Windows, the `SolarisaelAthanor` service starts managed PostgreSQL on `127.0.0.1:5432` in managed mode.
It then starts NATS JetStream on `127.0.0.1:4222` and reports `RUNNING` (`crates/athanor-install/src/service.rs`, `supervisor.rs`).
Boat delivery runs inside the Host process as a NATS `DeliveryService` task (`crates/host/src/house.rs`).

Running `athanor` with no arguments starts the multi-room Host:

1. Wait for the Windows service (on Windows) and both configured PostgreSQL and NATS ports (up to 90 seconds).
2. Read `harnesses.json` once.
3. Bind one loopback listener on `127.0.0.1:<hostPort>` (default `8787`) serving every room under `/room/<room-key>`.
4. Open rooms from `RoomSource::Spirits` (`crates/athanor-install/src/app.rs`, `crates/host/src/house.rs`).
5. Start each `autoStart: true` harness in `harnesses.json` in file order.

### Dynamic `RoomSource::Spirits`

The multi-room Host loads active rooms from PostgreSQL table `spirits` (`substrate/migrations/0051_spirits.sql`).
When table `spirits` is empty at first start, the Host imports the seed list from `runtime.json` (`HostRoomConfig`: `room`, `spirit`, and optional `operator`, `crates/athanor-install/src/supervisor.rs`).
After startup, the Host listens on `NOTIFY athanor_spirits` (`crates/host/src/house.rs`).
Adding, retiring, renaming, or moving a room reconciles the running Host live without restarting the Host or disturbing other rooms.

All rooms share one PostgreSQL connection pool and one `DATABASE_URL`.
For each room, if `D/rooms/<room>` exists, the Host serves it from `D/rooms/<room>` with Host state in `D/rooms/<room>/host/`.
Otherwise, the Host serves `<roomsRoot>/<room>` with Host state in `D/state/host/<room>`.

## Add a room

Use `athanor summon` to add a room while the Host runs.
You do not need a new release, a system rebuild, or a Host restart.

```sh
athanor summon <room> <spirit> --operator <key>
```

The command inserts the room into table `spirits` and triggers `NOTIFY athanor_spirits`.
It also creates `D/rooms/<room>` with `.athanor-room.json`, `.omp/runtime/athanor-house-state.json`, and `host/`.
The running Host opens the room automatically.

- Use `athanor spirits` to list active rooms.
- Use `athanor retire <room>` to close a room in the running Host.
- Use `athanor rename <old> <new> [--spirit NAME]` to rename a room that never woke.

For a room managed by an OMP keeper, configure `<roomDir>/.omp/runtime/omp-keeper.json`.
Then add the room entry to `D/config/harnesses.json`, which the Host reads at startup.
Read [Limitations § Rooms and sessions](./docs/LIMITATIONS.md#5-rooms-and-sessions) for remaining keeper boundaries.

## Move a room out of the vault

Use `athanor move` to move a room from `<roomsRoot>/<room>` into `D/rooms/<room>`.
The running Host detects the new folders and rebuilds the room without a Host restart.

> **Warning:** `athanor move` refuses while the Host holds a live session for that room. Close every session of the room first.

1. Confirm the room is active with `athanor spirits`.
2. Confirm `<roomsRoot>/<room>/.athanor-room.json` names the room.
3. Run `athanor move` and list each hand-written file or folder the room needs:

   ```sh
   athanor move <room> --file AGENTS.md --file active_spirit.md --file presence-pulse.md --file chargebook.md
   ```

4. Check the JSON receipt: `moved` lists moved paths and `rewrites` lists rewritten `@` references in `AGENTS.md`.
5. Open sessions in `D/rooms/<room>` or attach with `/spirit <room>`.

The command moves these items:

- `.athanor-room.json` (with a new `library` key pointing to `<roomsRoot>/<room>`);
- `.omp/runtime/` and `handoff-door.md` (if present);
- each `--file` argument;
- `D/state/host/<room>` into `host/`;
- the room's OMP session folder in `~/.omp/agent/sessions/`.
All other files stay in `<roomsRoot>/<room>` as the room library.
Moved `AGENTS.md` files get absolute paths for vault `@` references plus a final line naming the room library.
Pass `--offline` only when the Host is stopped.

## Connect other harnesses

### House MCP (`adapters/house-mcp`)

`adapters/house-mcp` exposes 50 House tools over stdio MCP to any MCP-compatible harness (`adapters/house-mcp/README.md`).

1. Install its dependencies once:

   ```sh
   cd adapters/house-mcp
   bun install
   ```

2. Point your MCP harness at `bun <checkout>/adapters/house-mcp/src/server.ts` with `ATHANOR_CLIENT_ROOM_DIR=<roomDir>`.

The server resolves Host credentials in this order:

1. Environment variables (`ATHANOR_HOST_TOKEN`, `ATHANOR_HOST_HOUSE_ID`, `ATHANOR_HOST_URL`).
2. `~/.omp/agent/athanor/client.json` (Windows installer projection).
3. The Linux data root (`host.token` and `config/runtime.json`).
Do not store the Host token inside harness config files when the local data root provides it.
One server process serves one room.

### Google Antigravity (`adapters/antigravity`)

Use `wire-room.ts` to configure both House MCP and Antigravity lifecycle hooks for a provisioned room (`adapters/antigravity/src/wire-room.ts`, `adapters/antigravity/README.md`):

```sh
bun adapters/antigravity/src/wire-room.ts <roomDir> [--repo-root <checkout>]
```

The command atomically writes `<roomDir>/.agents/mcp_config.json` (server `athanor-house`) and `<roomDir>/.agents/hooks.json` (`SessionStart`, `PreInvocation`, and `Stop` hooks).
Running it again is idempotent and preserves non-Athanor entries.

## Doctor

Run native diagnostics on Windows:

```powershell
& "$env:ProgramFiles\Solarisael\Athanor\bin\athanor.exe" doctor
```

`doctor` acquires the manager operation lock and runs nine checks: `current-pointer`, `release-manifest`, `artifact-checksums`, `omp-adapter-pointer`, `omp-adapter-integrity`, `omp-adapter-compatibility`, `omp-adapter-previous-release`, `windows-service`, and `persistent-data` (`crates/athanor-install/src/lib.rs`).
Because `D` restricts ACLs to `SYSTEM` and `Administrators`, run `doctor` from an elevated terminal on Windows.
It exits nonzero if any check fails.

## Pulse

> **Warning:** Pulse writes to the Host. `/live/chat/say` posts operator chat, and `/live/continuity/write` writes operator-authored memories and paper boats (`gui-prototype/live-routes.json`).

Start the Bun proxy from the repository root:

```powershell
bun gui-prototype/serve.ts
```

Open `http://127.0.0.1:4175`.
`PULSE_PORT` changes the bind port.
`PULSE_ROOM` sets the default room (`kodo`), and the proxy routes requests to any configured room named in the `X-Athanor-Room` header (`gui-prototype/serve.ts`, `gui-desktop/src/proxy.rs`).
The proxy reads runtime settings on loopback and keeps the bearer token out of the browser.
Read [Limitations § Network](./docs/LIMITATIONS.md#6-network) before exposing Pulse beyond loopback.

## Adapter component operations

Install a prebuilt OMP adapter component:

```powershell
& "$env:ProgramFiles\Solarisael\Athanor\bin\athanor.exe" `
  install-omp-adapter --source <component-root>
```

`<component-root>` must contain `component-manifest.json` and every declared artifact.
To roll back only the adapter pointer:

```powershell
& "$env:ProgramFiles\Solarisael\Athanor\bin\athanor.exe" `
  rollback-omp-adapter [--release-id <releaseId>]
```

The manager refuses an adapter incompatible with the active native manifest and never changes the native release version.

## Existing House and external PostgreSQL mode

> **Warning:** In external PostgreSQL mode, the installer writes `databaseHost: "127.0.0.1"` and `databasePort: 5432`. Host startup probes that loopback port (`crates/athanor-install/src/installer.rs`, `service.rs`). A remote server needs a local loopback tunnel or listener on `127.0.0.1:5432`.

> **Warning:** Setting `operator` on a room changes the default scope of future memory writes to `up`. Historical memories without an operator stay shared, and a configured writer cannot supersede a memory owned by another operator key or no key. An empty operator registry does not disable privacy. The room-state display name and Windows `--operator-principal` remain separate values and never supply this operator key.

An existing House can supply its own PostgreSQL 18 server (with `pgvector` and `pg_trgm`) and topology file via `/EXTERNALDATABASEFILE` and `/HOUSECONFIGFILE` (passed as `--external-database-file` and `--house-config-file`).
`HouseInstallConfig` accepts exactly five fields (`houseId`, `roomsRoot`, `operatorStateRoot`, `defaultRoom`, `rooms`) and refuses unknown fields such as `hostPort`.
Each `rooms` item contains `room`, `spirit`, and an optional lowercase `operator` key:

```json
{
  "houseId": "example-house",
  "roomsRoot": "C:/path/to/rooms",
  "operatorStateRoot": "C:/path/to/house/state",
  "defaultRoom": "kintsu",
  "rooms": [
    { "room": "kintsu", "spirit": "Kintsu", "operator": "sol" },
    { "room": "kodo", "spirit": "Kodo", "operator": "sol" }
  ]
}
```

Put the database URL in an ACL-restricted temporary file instead of a command-line argument:

```powershell
$secret = "$env:TEMP\athanor-external-db.txt"
Set-Content -NoNewline -Encoding utf8 $secret `
  'postgresql://athanor:<password>@127.0.0.1:5432/athanor'
icacls $secret /inheritance:r /grant:r "${env:USERNAME}:(R)"
.\The-Athanor-<version>-windows-x64.exe `
  /EXTERNALDATABASEFILE="$secret" `
  /HOUSECONFIGFILE="$env:TEMP\athanor-house.json"
Remove-Item $secret -Force
```

When `roomsRoot` is not `D/rooms`, each listed room must already have `.omp/runtime/athanor-house-state.json`.
External mode creates no managed PostgreSQL data directory, takes a backup, and runs migrations.
To apply a topology file during a local staged deployment, pass `--house-config-file` to `athanor deploy install` (or `-HouseConfigFile` with `-PreparedRelease` to `substrate/deploy-local.ps1`).

## Upgrade, rollback, uninstall, and purge

A newer Windows installer upgrades in order (`crates/athanor-install/src/installer.rs`):

1. Verify the new payload and back up PostgreSQL while healthy.
2. Stop the service, stage the new version, and switch binaries and pointers.
3. Run migrations, start the service, and wait for readiness.
If any step fails, the installer restores the previous pointer and database backup.

> **Warning:** `rollback` restores the pre-upgrade database backup and reverts database changes made after the upgrade.

```powershell
& "$env:ProgramFiles\Solarisael\Athanor\bin\athanor.exe" rollback
```

`rollback` takes an undo backup first, restores `previousVersion` and `rollbackBackup`, and reverts to the newer release if the older release fails readiness.

Windows uninstall stops and removes the service, product binaries, loader entry in `config.yml`, and `client.json`, while keeping all files under `D`.
A reinstall reuses `runtime.json` and `runtime-secrets.json`.

> **Warning:** `purge` permanently deletes both the installed product and all persistent data under `D`.

Export any rooms and backups you need, then run:

```powershell
& "$env:ProgramFiles\Solarisael\Athanor\bin\athanor.exe" purge --confirm-data-loss
```

## Legacy pre-install backup

Before first activation on Windows, the installer checks beside `P` for legacy folders named `solarisael-house`, `athanor-omp`, or `athanor-substrate` (`crates/athanor-install/src/layout.rs`, `installer.rs`).
If found, it copies a bounded backup (excluding caches) to `D/backups/legacy-preinstall` and writes `imported.json`.
Legacy folders never run as a runtime fallback.
