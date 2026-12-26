# Install The Athanor

The Athanor runs as your own user on Linux x86_64 or Windows x86_64.
Choose a storage mode before you install. An update cannot change it.

| Mode | Needs | Gives you |
|---|---|---|
| `vault` | Nothing else | Notes, search, Orihon and room chat in local files |
| `postgres` | Your own PostgreSQL 15 or newer, and NATS with JetStream | Every House tool |

The installers do not install PostgreSQL, NATS, OMP or Bun.
Read [Security](docs/SECURITY.md) before you store private material.

## Verify the download

The [release workflow](.github/workflows/release.yml) publishes these files as a GitHub prerelease:

```text
athanor-<version>-linux-x86_64.tar.gz
athanor-<version>-linux-x86_64.tar.gz.sha256
athanor-<version>-windows-x86_64-setup.exe
athanor-<version>-windows-x86_64-setup.exe.sha256
SHA256SUMS-linux-x86_64.txt      digests of the unpacked files
SHA256SUMS-windows-x86_64.txt
```

Releases are not signed. A checksum detects a damaged download, but it does not prove who published it.
Download only from the project's GitHub releases.

## Install on Linux

Replace `<version>` with the release number:

```sh
sha256sum -c athanor-<version>-linux-x86_64.tar.gz.sha256
tar -xzf athanor-<version>-linux-x86_64.tar.gz
./athanor-<version>-linux-x86_64/install.sh --mode vault
```

Use `--mode postgres` for PostgreSQL. The default is `vault`.
The script verifies the archive, activates the release and runs `athanor doctor`.
It installs the command at `~/.local/bin/athanor` and the House in `~/.local/share/athanor`.
It does not install or start a service.

> If you set `XDG_DATA_HOME`, pass `--root ~/.local/share/athanor` to every later `athanor` command.
> The script always uses that folder, but the command follows `XDG_DATA_HOME`.

### Configure the Host

The Host and Pulse read one private file. Create it with a random bearer token:

```sh
install -d -m 0700 ~/.config/athanor
(umask 077; printf 'ATHANOR_TOKEN=%s\n' "$(openssl rand -hex 32)" > ~/.config/athanor/house.env)
```

For `vault`, add a line that names your rooms. Without it, the House has one room, `study`:

```text
ATHANOR_ROOMS=study,garden
```

For `postgres`, [prepare the database](#prepare-postgresql) and add these lines instead:

```text
DATABASE_URL=postgresql://<user>:<password>@127.0.0.1:5432/athanor
NATS_URL=nats://<user>:<password>@127.0.0.1:4222
PULSE_ROOMS=study
```

### Start the services

The archive includes systemd user units for the [Host](installer/systemd/athanor-host.service) and [Pulse](installer/systemd/athanor-pulse.service):

```sh
mkdir -p ~/.config/systemd/user
cp athanor-<version>-linux-x86_64/systemd/*.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now athanor-host athanor-pulse
curl -fsS http://127.0.0.1:4174/health
```

Open Pulse at <http://127.0.0.1:4175>.

To run without systemd, export the variables and run `athanor run host` and `athanor run pulse` in separate terminals.

## Install on Windows

Compare the two digests, then run the setup program:

```powershell
Get-Content .\athanor-<version>-windows-x86_64-setup.exe.sha256
(Get-FileHash .\athanor-<version>-windows-x86_64-setup.exe).Hash.ToLower()
.\athanor-<version>-windows-x86_64-setup.exe
```

Setup needs no Administrator rights and creates no Windows service.
It puts the command in `%LOCALAPPDATA%\Programs\Athanor` and the House in `%LOCALAPPDATA%\Athanor`.

1. Choose Vault or PostgreSQL. For PostgreSQL, [prepare the database](#prepare-postgresql) first.
2. Open **1 - Athanor Host** in the Start menu. In PostgreSQL mode, it asks for both connection URLs once.
3. Open **2 - Pulse Server**. Keep both consoles open.
4. Open **3 - Open Pulse**.

Press Ctrl+C in each console to stop it. **Change service URLs** replaces the saved URLs.

The shortcuts create their own bearer token and ignore your `ATHANOR_*` room, address and token variables.
Their Vault House and Pulse therefore use only the `study` room.
To choose rooms or connect a harness, start the Host from PowerShell with a token that you keep:

```powershell
$env:ATHANOR_TOKEN = '<at least 32 printable characters, no spaces>'
$env:ATHANOR_ROOMS = 'study,garden'
& "$env:LOCALAPPDATA\Programs\Athanor\athanor.exe" run host
```

In PostgreSQL mode, also set `DATABASE_URL` and `NATS_URL`.
Omit `ATHANOR_ROOMS` to serve every active room.

## Prepare PostgreSQL

The Host does not create or migrate its tables.
Use an empty database whose user can create the `pgcrypto`, `pg_trgm` and `ltree` extensions.

Run this from the unpacked archive or a source checkout. On Windows, use Git Bash or another Bash shell in a checkout of the same version:

```sh
psql -X -v ON_ERROR_STOP=1 "$DATABASE_URL" -f substrate/schema_v1.sql
for file in crates/*/sql/install.sql; do
  psql -X -1 -v ON_ERROR_STOP=1 "$DATABASE_URL" -f "$file" || break
done
```

Run [`substrate/schema_v1.sql`](substrate/schema_v1.sql) once only. The `install.sql` files can run again.

Then register yourself and your first room:

```sh
psql -X -v ON_ERROR_STOP=1 "$DATABASE_URL" <<'SQL'
INSERT INTO operators(operator_key, display_name) VALUES ('alex', 'Alex');
INSERT INTO spirits(room, spirit_name, operator_key) VALUES ('study', 'Study', 'alex');
SQL
```

Room keys use lowercase words joined by hyphens. `house` and `all` are reserved.

Start NATS with JetStream enabled, authentication, and a loopback address.
The Host creates its own stream.

### Import an existing House

`athanor-import` copies a v0.7 database at migration 51, 52 or 53.
The target must have the tables above and no rows, so skip the registration step.
The source is opened read-only, and the copy commits completely or not at all.

```sh
export ATHANOR_IMPORT_SOURCE_URL='postgresql://...'
export ATHANOR_IMPORT_TARGET_URL='postgresql://...'
./bin/athanor-import --embedding-model '<model that wrote the stored vectors>' > import-receipt.json
```

Both database users need permission to run `pg_control_system()`.
Omit `--embedding-model` if you do not know the model. Search then ignores the imported vectors.
Before you use the target, repeat the command with `--idempotent` to verify the copy.

## Add or retire a room

In Vault mode, change `ATHANOR_ROOMS` and restart the Host.

In PostgreSQL mode, a running Host opens a new room after this transaction:

```sql
BEGIN;
INSERT INTO spirits(room, spirit_name, operator_key) VALUES ('garden', 'Garden', 'alex');
NOTIFY athanor_spirits;
COMMIT;
```

To retire a room, call `spirit_step` with `retire` from that room in OMP. Its records remain.
A retired room has no connection, so reopen it in SQL:

```sql
BEGIN;
UPDATE spirits SET status = 'active', retired_at = NULL WHERE room = 'garden';
NOTIFY athanor_spirits;
COMMIT;
```

`ATHANOR_ROOMS` limits a PostgreSQL Host to the rooms you list. Each one must be active at startup.
Pulse has its own fixed list: set `PULSE_ROOMS` and restart Pulse.

## Connect a harness

Use a source checkout of the same version for the adapters, and install their dependencies with Bun:

```sh
bun install --frozen-lockfile
```

> Do not run this inside the installed `releases` folder. An extra file there fails the release check.

Every adapter reads four variables:

| Variable | Value |
|---|---|
| `ATHANOR_URL` | `http://127.0.0.1:4174` |
| `ATHANOR_TOKEN` | The Host's bearer token |
| `ATHANOR_ROOM` | One room key |
| `ATHANOR_OPERATOR` | The room's operator key. Vault ignores it, but it must still be a valid key. |

Set them in the environment that starts the harness. Do not give the harness `DATABASE_URL` or `NATS_URL`.

### OMP

```sh
omp -e /path/to/the-athanor/adapters/omp/index.ts
```

The repository pins its OMP types at 19.4.11. See [Usage](USAGE.md#start-a-session) for the first session.

`athanor keeper` can restart OMP in place. Run it from your project folder:

```sh
athanor keeper --room study --host-url http://127.0.0.1:4174 -- \
  omp -e /path/to/the-athanor/adapters/omp/index.ts \
      -e /path/to/the-athanor/installer/keeper-session.ts
```

Use `/athanor-restart` when OMP is idle. The keeper runs the same command again, so add OMP's own resume option if you want the same conversation.
Each room accepts one keeper.

### MCP

Configure a stdio server with the four variables:

```sh
bun /path/to/the-athanor/adapters/house-mcp/src/server.ts
```

### Google Antigravity

Put a marker named `.athanor-room.json` in the folder that Antigravity opens:

```json
{ "room": "study" }
```

With the four variables set, run:

```sh
bun /path/to/the-athanor/adapters/antigravity/src/wire-room.ts /path/to/room
```

This adds the MCP server and three hooks to the folder's `.agents` configuration and keeps other entries.
It saves the room key but no credentials, so start Antigravity with the same variables.

## Host settings

| Variable | Default | Purpose |
|---|---|---|
| `ATHANOR_BIND` | `127.0.0.1:4174` | Host address. It must be loopback. |
| `PULSE_PORT` | `4175` | Pulse port on `127.0.0.1` |
| `ATHANOR_EMBED_URL` | None | Ollama embedding endpoint, HTTPS or loopback HTTP |
| `ATHANOR_EMBED_MODEL` | None | Set together with the URL |
| `ATHANOR_EMBED_DIMENSIONS` | `2048` | Vector length |
| `ATHANOR_EMBED_TIMEOUT_SECS` | `10` | 1 to 120 seconds |
| `ATHANOR_JEV_ENABLED` | Off | `1` turns on the Jev judge. Takes `1`/`0`, `true`/`false`, `yes`/`no` or `on`/`off` |
| `TYPESAFE_API_KEY` | None | Required when Jev is on |
| `ATHANOR_JEV_URL` | TypeSafe's endpoint | HTTPS or loopback HTTP. Proxy variables are ignored |
| `ATHANOR_JEV_MODEL` | `jev-latest` | Model name |
| `ATHANOR_JEV_TURN_TIMEOUT_MS` | `1500` | 100 to 5,000. The most that Jev can add to one turn |
| `ATHANOR_JEV_GIGA_TIMEOUT_MS` | `12000` | 500 to 30,000, for each GIGA event |

Embeddings are optional and need PostgreSQL mode. Without them, Recall searches words.
Jev is optional and needs PostgreSQL mode. It picks the Recall mode for `auto` turns, orders Recall results and judges GIGA evidence. When it fails, the House uses its local rules. [What leaves the computer](docs/SECURITY.md#what-leaves-the-computer) lists what Jev receives.
If you change the Host address, set `ATHANOR_URL` for Pulse and the adapters.

## Back up

Stop the Host first. There is no `athanor backup` command.

- **PostgreSQL mode:** run `pg_dump --format=custom` and copy the House's `state` folder.
- **Vault mode:** copy the House's `vault` and `state` folders.

> In PostgreSQL mode, keep `state/house.key` with the database and restore the House to the same absolute path.
> Room capabilities depend on both. If either changes, the Host refuses to open its rooms.

## Update

`athanor check-update` compares versions and never installs anything.
GitHub's latest-release address omits prereleases. For one, pass its API address with `--api-url`:

```sh
athanor check-update --api-url https://api.github.com/repos/solarisael/the-athanor/releases/tags/v<version>
```

On Linux, verify and unpack the new archive, make a backup, then run:

```sh
systemctl --user stop athanor-pulse athanor-host
athanor update --bundle "$PWD/athanor-<version>-linux-x86_64"
install -m 0700 athanor-<version>-linux-x86_64/bin/athanor ~/.local/bin/athanor
athanor doctor
```

In PostgreSQL mode, run the new archive's `install.sql` loop from [Prepare PostgreSQL](#prepare-postgresql) before you restart.
Then start both services. Update your adapter checkout to the same version.

On Windows, stop both consoles and run the new setup program. It keeps your storage mode.

## Roll back or recover

Stop the Host and Pulse before you change releases.

| Command | Effect |
|---|---|
| `athanor status` | Show the active version, storage mode and install phase |
| `athanor doctor` | Verify release files and test write access |
| `athanor rollback` | Return to the release before the last update, once |
| `athanor recover` | Finish recovery after an interrupted update |
| `athanor uninstall` | Deactivate the release and keep all data |

`doctor` does not test the Host, PostgreSQL or NATS.
`rollback` changes program files only. Restore your own backup to undo a database change.

## Uninstall

On Windows, uninstall from Settings. The House data stays in `%LOCALAPPDATA%\Athanor`.

On Linux:

```sh
systemctl --user disable --now athanor-pulse athanor-host
athanor uninstall
rm ~/.config/systemd/user/athanor-{host,pulse}.service ~/.local/bin/athanor
```

The House folder keeps your data and the old releases. Delete it yourself only when you no longer need them.

## Build from source

Linux needs Git and the Rust version in [`rust-toolchain.toml`](rust-toolchain.toml):

```sh
bash installer/build-linux-release.sh --version <version> --out /path/to/output
```

Windows needs PowerShell 7, Git, Rust, MSVC and Inno Setup 6.3 or newer. The output folder must be empty:

```powershell
./installer/build-windows-release.ps1 -Version <version> -Out C:\path\to\output
```

To try a disposable House without installing it:

```sh
bash scripts/sandbox-house.sh --mode vault
```

It prints the address and token, and deletes everything when you stop it.
