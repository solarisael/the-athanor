# athanor-install

The native installer and the managed runtime for the House. It builds the single executable (`athanor` on Linux, `athanor.exe` on Windows). Every mode is a door of that binary. Windows owns the native installer and Windows service host; Linux resolves roots through XDG state directories (`src/layout.rs`) and shuts the Host down cleanly on `SIGINT` or `SIGTERM` (`src/app.rs`).

### installer

`src/installer.rs`. Install, upgrade, rollback, and removal. Every public entry takes the operation lock first.

- **Install and upgrade.** `install` validates the manifest, resolves and validates the House configuration, runs the preflight, then refuses a version that is already active.
- **Install order.** It creates the directories, restricts the access list, writes a missing room state file under its own rooms root, backs up the database, and imports a legacy tree once. It then stops the service, stages the release, verifies it, renames it into place, and verifies it again. Next it copies the manager binary, writes the configuration, the secrets, and the pointers, and migrates the database. Last, it installs and starts the service, waits for readiness, then writes the operator integration (`installer.rs:315-420`).
- **Staged activation.** Artifacts land in a hidden staging directory, then move with one rename. Verification runs before the rename and again after it.
- **Failed install.** A failure restores the prior installation and reports both the original error and every restoration failure. Nothing is silently half applied.
- **Restore order.** The restore replaces the pointers, then the database, then the configuration and the secrets, then the remaining files. It removes the failed release, then restores or removes the service.
- **Rollback.** `rollback` needs a retained previous version and its pre-upgrade backup. It takes an undo backup, stops the service, writes both pointers, restores the database, then starts and waits. Every step restores the newer release when it fails.
- **Install the OMP adapter.** `install_omp_adapter` verifies the component, checks compatibility against the active native release, retains the release, then moves the pointer.
- **Roll back the OMP adapter.** `rollback_omp_adapter` takes a named release or the retained previous one. It refuses a release that is already active, and it refuses an identity that does not match its manifest.
- **Component pointers.** The pointer holds the format, the active release identifier, and the previous one. A failed write restores the prior pointer.
- **Component transition.** A compatible active component stays. Otherwise the fallback inside the native release is verified, retained, and made active.
- **Retention.** `retain_component_release` copies into a random pending directory, verifies the copy against the source manifest, then renames it. A failed staging directory is removed.
- **Pruning.** Pruning keeps the active release and the previous one, and deletes every other directory. It verifies both retained releases before it deletes anything, and it collects every failure.
- **Snapshot machinery.** `capture_install_rollback` snapshots the two pointers, the configuration, the secrets, the manager binary, the loader, the legacy marker, every room state file, and both operator files. An absent file is snapshotted as absent, so a restore removes it.
- **Native verification.** `verify_native_release` compares the retained manifest with the declared one, then checks the size and the SHA-256 digest of every artifact.
- **Preflight.** It verifies every staged artifact, requires a valid adapter fallback, requires a room state file outside its own rooms root, and requires absolute operator paths with a present loader.
- **Configuration.** `write_configuration` writes the runtime file and, on first install, generates a 32-byte host token and a 32-byte database password. It restricts the access list on the secret file and its directory.
- **Memory ownership.** Each room accepts an optional `operator` key.
  Installation and startup validate the key through `OperatorKey`.
  The desktop Host receives that key and does not derive it from the room-state display name.
- **Operator integration.** `write_operator_integration` writes the client projection, restricts it to the operator, then registers the loader. The projection holds one `hostUrl` for the House and a `rooms` map, not one endpoint per room (`installer.rs:1434-1460`; `omp.rs:14-22`).
- **Legacy import.** `import_legacy_once` runs one time. A marker file stops every later attempt.
- **Uninstall and purge.** `uninstall` stops and removes the service, unregisters the loader, removes the client directory, then removes the program tree. `purge` adds the data tree and demands explicit confirmation.
- **Pointer lineage.** Reads and writes refuse an unsafe version and refuse a previous version equal to the active one.

### boundaries

`src/boundaries.rs`. The seam traits and their native implementations.

- **`FileSystem`.** Twelve operations: exists, read, list directories, validate a regular file, create directories, copy, write atomically, rename, remove a file, remove a tree, restrict the access list, and restrict it for one user.
- **`OperationLock`.** One process mutex plus one named Windows mutex. It waits up to 30 seconds, then fails. The guard releases and closes the handle on drop.
- **`ServiceManager`.** Five operations: install or update, start, stop, remove, and test for installation.
- **`RuntimeControl`.** Five operations: back up the database, import a legacy tree, migrate, restore, and wait for readiness.
- **`SecretSource`.** One operation that fills a buffer with random bytes.
- **`NativeFileSystem`.** It walks every path part and refuses a symbolic link or a reparse point. An atomic write goes through a `.new` file and one rename.
- **Access lists.** `icacls.exe` breaks inheritance and grants the system account and the administrators group. The user variant resolves the caller when the name carries no domain.
- **`OsSecrets`.** It reads from the random source of the operating system.
- **`ScServiceManager`.** It drives `sc.exe`. A start waits up to 120 seconds for the running state and fails early on a stop. A stop and a delete tolerate the missing-service codes.
- Every trait keeps the installer testable. The tests supply their own file system, services, runtime, and secrets.

### supervisor

`src/supervisor.rs`. The managed child processes of the House.

- **`Processes` trait.** Five operations: spawn, test readiness, request a stop, wait for exit, and kill a verified child.
- **Start order.** `run` starts each child in order, reports `Spawned`, then waits up to 90 seconds for readiness. While it waits it reports `Waiting` every 5 seconds. A failure stops every child it already started.
- **Startup evidence.** Each child's stderr lands in `<data>/logs/<name>.stderr.log`. A child that exits before readiness fails the start with its name, its exit status, and the last 2 KiB of that file.
- **Stop order.** `stop` reverses the start order. It requests a graceful stop, waits up to 30 seconds, then kills the child.
- **Verified kill.** The supervisor refuses to kill a name it does not own. It never touches an unverified process identifier.
- **Graceful stop.** On Windows it sends a break event to the process group of the child.
- **Readiness.** A child is ready when a loopback port accepts a connection, or when a readiness file exists. A stale readiness file is removed before the spawn.
- **`runtime_plan`.** It builds the child list: PostgreSQL first, in managed mode only, then NATS with JetStream. The list holds nothing else (`supervisor.rs:432-475`).
- **Plan validation.** It requires loopback addresses, an absolute rooms root, at least one room, safe and unique room keys, and unique ports that avoid the database and broker ports.
- **No Host children.** The supervisor starts no Host. `app.rs` builds `(host::HouseConfig, host::RoomSource::Spirits { seed, factory })` through `host_rooms()` and serves every active room in one Host process (`app.rs:38-109,178-179`). See [app](#app).
- **`prepare_service_console`.** It ignores console control events, so a break sent to a child never stops the service.

### harness

`src/harness/`. The operator harnesses the canonical app owns, and the loopback door that starts and stops them.

- **Registry.** `config.rs` reads `config/harnesses.json`. Format 1 declares each harness with an identifier, a label, an absolute program, arguments, an absolute workspace, and the console mode.
- **One console mode.** `new_window` is the only spelling. A harness an operator looks at must not look like a service child of `supervisor.rs`.
- **No drivers.** A harness is a process. An entry that declares a `driver` field is refused, and the refusal tells the operator to name `athanor.exe` as the program with `keeper` as its first argument. The app holds no OMP driver: the keeper owns the console and the OMP child, and the app supervises the keeper.
- **Bounds.** An identifier holds ASCII letters, digits, `-`, `_` or `.`. An identifier and a label hold 1 to 128 characters. A duplicate identifier is refused. An absent registry file is an app with no harnesses, and a malformed file is a refusal.
- **Ownership.** `owner.rs` keeps every child handle. Before it spawns a keeper it tries the room's `omp-keeper.lock`; a lock another process holds is reported as running with the detail `held by another owner`, and nothing is spawned. It starts, stops, and restarts one harness by identifier, and it reports one status for each declared harness: running with its process identifier, stopped, or failed with its detail. A stop waits 15 seconds, then reports the child is still alive.
- **Shutdown.** `shutdown` stops every child this app owns and reports each child that does not stop cleanly.
- **Control.** `control.rs` binds a loopback socket on an ephemeral port. It reads one JSON line for each connection, validates it, checks the token, then dispatches List, Start, Stop, or Restart (`control.rs:31-42,66-118`).
- **Control reach.** The control token is random for each run, and the app never prints or exports it (`app.rs:157`; `config.rs:265-271`). `CONTROL_TOKEN_ENV` and `CONTROL_ADDR_ENV` exist, but no code in the repository reads them (`control.rs:18-19`). Under `athanor start` the readiness JSON goes to a null stdout (`cli/start.rs:139-141`).

### native_runtime

`src/native_runtime.rs`. The runtime seam over the installed substrate binary.

- **`backup_database`.** It runs the substrate backup, keeps 3 backups, then returns the newest manifest.
- **`migrate_database`.** It runs the substrate migrations inside a temporary database session.
- **`restore_database`.** It reads the database name out of the address and passes it as an explicit confirmation.
- **`wait_ready`.** It runs the health command and skips the embedding check.
- **`import_legacy`.** It copies a legacy tree with a bounded depth of 8 and a bounded entry count. It skips `node_modules`, `target`, `.venv`, and `__pycache__`.
- **`with_database`.** In managed mode it initializes the data directory when needed, starts PostgreSQL, creates the database on first use, runs the action, then always stops PostgreSQL. External mode runs the action directly.
- **`initialize_postgres`.** It runs `initdb` with the `scram-sha-256` method and UTF-8 encoding. The password file is removed straight after use.
- **Address.** An external address wins. Otherwise the managed loopback address is built from the stored password.
- **Staging override.** `ATHANOR_INSTALL_STAGING_BIN` selects the staged substrate for pre-upgrade backup. `PG_BIN_DIR` selects PostgreSQL tools from that same release root.

### component

`src/component.rs`. The manifest and the pointer for the OMP adapter.

- **`ComponentManifest`.** It holds the format, the component name, the version, the release identifier, the compatibility, and the artifacts.
- **Validation.** It requires format 1, the `omp-adapter` name, a safe version, at least one artifact, safe relative paths, lowercase digests, sorted paths, and no duplicate path.
- **Release identity.** The release identifier is the version plus a SHA-256 digest over a canonical identity block. A manifest that names a different identifier is refused.
- **Compatibility.** A component matches a native release when the host, substrate, and delivery interface numbers agree and the schema version agrees.
- **`ComponentPointer`.** It validates the format and both release identifiers, and it refuses a pointer that names its active release as the previous one.
- **`read_verified_component`.** It reads the manifest, validates it, then checks the size and the digest of every artifact on disk.
- Typed errors name each failure exactly. Nothing degrades into a generic message.

### manifest

`src/manifest.rs`. The release manifest for the native product.

- **Pinned versions.** The module pins the schema, the platform, PostgreSQL, pgvector, and NATS.
- **Validation.** It requires format 1, the `the-athanor` product, a safe version, the `windows-x64` platform, and the exact required schema.
- **Compatibility.** All six compatibility fields must match the pinned values exactly. A mismatch reports every observed value.
- **Rollback contract.** The manifest must require a database restore and must retain at least 2 versions.
- **Artifacts.** Paths must be relative, must hold only normal parts, and must not use a backslash. Digests must be 64 hexadecimal characters. Duplicate paths are refused.
- **`verify_bytes`.** It compares the size first, then the SHA-256 digest without regard to case.

### service

`src/service.rs`. The Windows service host, held in the inline `windows` module.

- **`dispatch`.** It hands the service name and the entry function to the service control dispatcher.
- **`run`.** It registers the control handler, reports a pending start, prepares the console, reads the pointer, the configuration, and the secrets, builds the runtime plan, then starts the supervisor.
- **Checkpoints.** Every `Spawned` and `Waiting` report advances the start checkpoint, so a slow start never looks hung.
- **Control handler.** Stop and shutdown signal the channel. Interrogate succeeds. Anything else reports that it is not implemented.
- **Shutdown.** The service waits on the channel, reports a pending stop, stops every child, then reports the stopped state.
- **Status.** Every status carries the type, the state, the accepted controls, the checkpoint, and a 30-second wait hint while pending.
- **Failed start.** When `run` fails, the service reports `STOPPED` with `ERROR_SERVICE_SPECIFIC_ERROR` and service code 1, and writes the reason to `service-startup-trace.log` and `service-startup-error.log`. SCM never stays in `START_PENDING`.
- Outside Windows `dispatch` fails with a clear message.

### omp

`src/omp.rs`. The projection and the loader registration for the operator client.

- **`ClientProjection`.** Format 2. It holds the house identifier, the host token, the state root, one `hostUrl`, the default room, and a `rooms` map from each room to its spirit (`omp.rs:14-22`). There are no per-room endpoints.
- **Validation.** It requires format 2 and a non-blank house identifier, host token, `hostUrl`, and default room. The state root must be absolute, and `rooms` must hold the default room. Every room needs a safe room key and a non-blank spirit (`omp.rs:25-55`).
- **Room address.** `room_ws_url` builds `{hostUrl}/room/{room}/athanor/v1/ws`. It refuses a room that `rooms` does not hold (`omp.rs:71-81`).
- **`register_extension`.** It finds the `extensions:` block, removes every entry owned by the Athanor, appends the stable loader, then keeps the original line ending. A missing block is appended.
- **`unregister_extension`.** It removes only the exact loader line and leaves every other entry untouched.
- **Ownership test.** An entry counts as owned when it names an adapter entry file under a known Athanor path, or when it names the stable loader.

### layout

`src/layout.rs`. Every install path in one place.

- **Roots.** On Windows, the program root and the data root sit under `Solarisael/Athanor` in `ProgramFiles` and `ProgramData` (`layout.rs:53-59`). On Linux, the program root is the folder of the running executable (`layout.rs:60,65-92`). The data root is `$XDG_STATE_HOME/athanor`, else `$HOME/.local/state/athanor`. `ATHANOR_PROGRAM_ROOT` and `ATHANOR_DATA_ROOT` override both, only when both are set (`layout.rs:48-52,61`). On Linux, a root that cannot be found gives an error that names the two variables. The service ignores these overrides (`service.rs:280-286`).
- **Program paths.** Versions, one version, the manager binary, the loader, the current pointer, the adapter root, the adapter versions, one adapter version, and the adapter pointer.
- **Data paths.** The runtime configuration, the secrets, the backups, the PostgreSQL data, the NATS data, the logs, the rooms, the Host state, and the legacy backup.
- **Names.** The service name, the display name, the pointer file name, and the three legacy directory names.
- **`safe_version`.** A version holds at most 128 characters, starts with a letter or a digit, uses only letters, digits, dots, hyphens, and plus signs, and never holds two dots together.

### lib

`src/lib.rs`. The module list and the `doctor` report.

- **`doctor`.** It takes the operation lock, then runs up to nine checks and returns one report with an overall verdict (`lib.rs:40-247`).
- **Checks.** The current pointer, the adapter pointer, the Windows service, and the persistent data are always checked. The release manifest is checked when the current pointer parses, and the artifact digests when the manifest is valid. Adapter integrity is checked when the adapter pointer is valid. Adapter compatibility is checked when integrity passes. The previous adapter release is checked when the pointer names one.
- **Honesty.** A missing or unparsable file becomes a failed check with the reason. `doctor` never guesses a version.
- The report carries the installed version, the service state, the data state, and every check with its own detail.

### cli

`src/cli/`. The single executable's doors. Running `athanor` with no arguments starts the Host; the first argument names every other mode (`cli/mod.rs:48-84`).

- **Modes.** `status`, `start`, `keeper`, `chat`, `deploy`, and `doctor` provide the main operator commands.
  `summon`, `retire`, `rename`, `move`, and `spirits` manage rooms in the PostgreSQL spirit record and room folders.
  `launch-session` runs a Host-prepared one-use terminal relaunch from a launch manifest (`cli/launch.rs`).
  `install`, `update`, `install-omp-adapter`, `rollback-omp-adapter`, `rollback`, `uninstall`, and `purge` provide installation operations.
  `service` runs under the Windows service manager. `help` lists the modes.
- **`summon`, `retire`, `rename`, and `spirits`.** `cli/spirits.rs` edits table `spirits` and notifies the running Host on `athanor_spirits`: `summon ROOM SPIRIT --operator NAME` adds a room and prepares its folder, `retire ROOM` retires a room so the Host closes it, `rename OLD NEW [--spirit NAME]` renames a room that has not woken, and `spirits` prints active rooms as JSON.
- **`move`.** `cli/room_move.rs` moves a room out of `roomsRoot` into `<dataRoot>/rooms/<room>` (`--file NAME`, `--offline`), so the running Host rebuilds the room at its installed path.
- **`launch-session`.** `cli/launch.rs` accepts `--manifest FILE`, validates and deletes the one-use manifest, strips `ATHANOR_KEEPER_INSTANCE_ID`, applies the room and profile environment, and launches the target program.
- **`status`.** One JSON matrix. Each component reports installed, running, reachable, and healthy, or `null` when the mode has no honest way to know. The service is read through `sc query`; PostgreSQL, NATS, and Ollama through their ports; the Host through its port and its room health route; each registered keeper through its lock. `missing` lists what the House needs and does not have; `elevationRequired` lists the part of `missing` that needs administrator rights.
- **`start`.** Starts only what `status` reports missing, in order. The service starts only with `--service`, through `sc start`; a denied start is the typed refusal `needs_elevation` and exit code 3. PostgreSQL and NATS are waited for after the service. The Host starts detached and is waited for on its port. Keepers are never started; the report names the command.
- **`deploy`.** `prepare` runs the source deployment driver with `-PrepareOnly`.
  `install RECEIPT` runs that driver with `-PreparedRelease`.
  `--house-config-file FILE` changes the House configuration during installation.
  The driver receives the absolute path as `-HouseConfigFile`.
  `--source DIR` selects the checkout explicitly. Invalid selections refuse without fallback.
  Otherwise, installation searches the receipt ancestry before the current directory ancestry.
  Preparation searches the current directory ancestry.
  The CLI passes arguments without a shell expression and reports the driver exit status.
  Execution requires Windows and PowerShell 7. Help requires no runtime configuration.
- **`keeper`.** The `omp_keeper` crate's loop for one room. The room is named one of two ways. `keeper ROOM` reads the harness registry and takes the config of the entry that answers to ROOM: its harness id, its id without the `-omp` suffix, or the last folder of its workspace, case-insensitively. A name no entry answers to is refused, and the refusal lists the rooms the registry has. `keeper --config FILE` takes the config path as written.
- **Bare room words.** The installer never writes a room command. The operator places one `bin\<room>.cmd` per room with the body `@"%~dp0athanor.exe" keeper <room> %*`. The shim resolves the exe beside itself, so an update never leaves it stale.
- **`chat`.** The terminal mouth for the chat projection.
- **Installation modes.** They build the layout as **Roots** describes, then hand the four native seams to the installer. `--staging` and `--manifest` are required for install and update. `--external-database-file`, `--house-config-file`, and the three operator flags are optional; `--omp-config`, `--client-config`, and `--operator-principal` must arrive together.
- **Help.** `help` lists the modes. `deploy help` shows preparation, installation, source selection, and downtime instructions.

### app

`src/app.rs`. The Host start order. Running `athanor` with no arguments runs `app::run` (`cli/mod.rs:48-55`).

- **Start order.** `run` takes these steps in order (`app.rs:142-217`):
  1. It initializes tracing to stderr.
  2. It builds the install layout from the environment (`InstallLayout::from_environment`).
  3. It reads and validates `runtime.json` and the secrets (requiring installed NATS credentials).
  4. It calls `service::ensure_running`. On Windows, this waits until the service runs and the PostgreSQL and NATS ports accept. On other platforms, it waits only for the two ports.
  5. It loads `harnesses.json` one time, draws a random control token, and attaches the cutover state root.
  6. On Windows, it installs a console control handler (`console_control`, `app.rs:115-132`).
  7. It binds the control server on `127.0.0.1:0`.
  8. It calls `host_rooms(&layout, &config, &secrets)` (`app.rs:76-109`) to build `(host::HouseConfig, host::RoomSource::Spirits { seed, factory })`, then starts the Host with `host::start(house, rooms)` (`app.rs:178-179`).
  9. It starts each `autoStart` harness in file order. It collects each failure and continues.
  10. It prints the readiness JSON to stdout, then waits on the Host. On Unix, `wait_for_stop_signal` listens for `SIGINT` or `SIGTERM` and calls `host.shutdown()` (`app.rs:221-250`).
- **`RoomPlaces` and `host_rooms`.** `RoomPlaces` (`app.rs:38-72`) resolves each room's paths: a room under `<dataRoot>/rooms/<room>` stores Host state in `host/` and points `house_dir` at `<roomsRoot>/house`; a legacy room under `<roomsRoot>/<room>` stores Host state in `<dataRoot>/state/host/<room>` with `house_dir: None`. `host_rooms()` builds the shared `host::HouseConfig`, turns `runtime.json` rooms into the initial `seed`, and supplies a `RoomFactory` closure so the Host opens rooms dynamically from PostgreSQL `spirits`.
- **`ensure_running` on Windows.** It starts the service one time when the service is stopped. It fails when the service is still stopped after the request. Readiness means the service runs and both ports connect within 90 seconds (`service.rs:39-111`).
- **`ensure_running` on other platforms.** The operating system's service manager starts PostgreSQL and NATS, such as systemd. `ensure_running` waits until both ports connect within 90 seconds. It writes a progress line every 5 seconds (`service.rs:369-422`).
- **Database probe.** `ensure_running` always probes the configured database port, also when the database mode is external (`service.rs:39-111,369-422`).
- **Rooms.** One Host process serves every active room on `127.0.0.1:hostPort` with one bearer token. [`ARCHITECTURE.md`](../../docs/ARCHITECTURE.md#31-one-process-many-rooms) lists the source of every `HostConfig` field (`app.rs:38-109`).
- **Waits.** The Host waits for the service. Harnesses start only after `host::start` returns. A harness start does not wait for that harness to be ready (`app.rs:154,178-190`).
- **Shutdown.** When `RunOwner` drops, it shuts the harnesses down (`app.rs:134-140`). On Windows, a Ctrl, close, logoff, or shutdown event shuts the owner down, and the process exits with 0 (`app.rs:115-132,163-176`). On Unix, `SIGINT` or `SIGTERM` shuts the Host down through `wait_for_stop_signal`, and `RunOwner` then stops owned harnesses (`app.rs:212-250`).
- **Other platforms.** The service mode is Windows only (`service.rs:361-364`). See [`LIMITATIONS.md`](../../docs/LIMITATIONS.md#3-linux-today).

### endpoints

`src/endpoints.rs`. The managed defaults.

- The database user and the database name are `athanor`. The database port is 5432. The NATS port is 4222 (`endpoints.rs:3-12`).
