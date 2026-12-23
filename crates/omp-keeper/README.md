# omp-keeper

The keeper owns the console seam. It starts omp as a child, waits for the exit,
asks the House for a restart intent, and starts omp again. No service can do
this work, because the terminal belongs to the operator, not to a service.

This crate is a library. The keeper runs as one mode of the one exe. Name the
room by its registry name, or name the config file:

```powershell
athanor keeper kodo
athanor keeper --config <room>\.omp\runtime\omp-keeper.json
```

A room word on its own, `kodo`, is a shim `bin\kodo.cmd` beside the exe. The
operator places one per room. Its body is `@"%~dp0athanor.exe" keeper kodo %*`.

## Who owns the keeper

The keeper owns omp. The operator starts the keeper. While it runs, the keeper
holds `omp-keeper.lock` open with no sharing. The lock file sits next to the
config file (`src/keeper.rs:141-159`). A second keeper for the same room then
refuses to start and names the lock.

The single-keeper lock works on Windows only. Off Windows the keeper creates the
lock file but excludes nothing (`src/keeper.rs:161-169`).

On an installed House, the Host can also start a keeper as an ordinary process
harness: the registry entry names `athanor.exe` as the program and
`keeper --config <room runtime>/omp-keeper.json` as the arguments. Before it
spawns, the Host tries the same lock; a room whose keeper is alive elsewhere is
reported as running and never spawned again. The Host holds no OMP driver.

Embedded callers drive the loop through `run_controlled` (`src/keeper.rs:216-240`)
using `src/control.rs`:

- `StopControl` provides a clonable, process-local stop flag (`request_stop` / `is_stop_requested`) so a caller ends the loop cleanly without killing the host process.
- `KeeperObserver` (`child_started(pid)` and `child_stopped(pid)`) reports the live OMP child process identifier, with `NoopObserver` for standalone runs.
- `ConsoleMode` (`src/config.rs:11-16`) selects `ConsoleMode::Inherit` for standalone terminal runs or `ConsoleMode::NewWindow` for interactive child windows owned by a harness.

Each spawned OMP child receives a fresh UUID in `ATHANOR_KEEPER_INSTANCE_ID`
(`KEEPER_INSTANCE_ENV`, `src/keeper.rs:38-48`). When the keeper inspects a
pending restart intent, `requested_by_own_child` (`src/keeper.rs:58-67`) hashes
its current child instance id with SHA-256 and compares the hex digest against
`intent.requester_instance_sha256`. A workspace match alone is never enough: an
intent armed by a sibling session in the same workspace never claims or kills
this keeper's child.

The installed OMP loader does not start the Host. It probes Host health, warns
when the Host is absent, and loads anyway
(`adapters/omp/installed-loader.ts:551-579,753-759`). `athanor start` starts
the Host (`crates/athanor-install/src/cli/start.rs:133-161`). Only the keeper
is the parent of an omp session.

## What the keeper does

1. Start omp with the exact command from the config file. The child inherits the
   console. The keeper never detaches the child and never hides its window.
2. Wait for the child exit. Exit code 87 means "armed exit, restart me". The code
   is only a hint. The keeper asks `restart_status` after every exit code.
3. Resolve the current substrate program. Read `<programRoot>/current.json`, then
   use `versions/<version>/bin/athanor-substrate.exe`. The keeper resolves this
   path again for every substrate child it starts, so a release change during a
   session takes effect.
4. Start the substrate as a child and speak newline-delimited JSON to it.
5. Read the answer:
   - No pending intent: print one line and exit. The exit code says whether the
     child had armed an exit that nobody served.
   - Pending intent in `requested` or `exiting`: claim it, transition it to
     `relaunching`, then start omp again with the same command.
   - Pending intent in another state: print one line and exit. Only `requested`
     and `exiting` accept a claim.
6. Hold the relaunch open until the House confirms the successor. The successor
   proves itself with `restart_verify`. The keeper then asks `restart_status`
   about its own intent by id, because only that read reports a terminal state.
   One answer is proof: our own intent id, reported `verified`. Anything else is
   not. A successor that is never confirmed inside the intent's relaunching
   deadline is killed, and the attempt counts as failed.
7. Stop when the House refuses. A storm-guard refusal ends the loop with a plain
   message that says omp is not running.
8. Wait when the House cannot answer. See "An absent House" below.

## An absent House

Silence from the House is not a decision. The substrate child can die before
it answers, or answer `database` because its Postgres cannot be reached. The
keeper reads both as "the House is away", never as a refusal:

- After an armed exit (87), the keeper asks again every 2 seconds until the
  House answers. The same holds for the claim and for every transition. The
  House alone decides when a restart is dead: it refuses a lapsed intent when
  asked, and that refusal ends the loop like any other.
- During the verify watch, the relaunched omp keeps running while the House is
  away. Only a finish without a verify, or the relaunching deadline the House
  published, ends the attempt. A silent window read never borrows the deadline
  of an earlier attempt; the keeper asks again until the House names this one.
- After an exit that did not arm (any code but 87), the keeper asks once. If the
  House cannot answer, the keeper says so and exits 1, so an absent House never
  holds the console after an ordinary quit.
- A substrate child whose line breaks is killed, and the next ask starts a fresh
  one from the current release pointer. A child that answers `database` is
  alive, so the keeper keeps it and asks it again.

The console says when the House goes away, once a minute while it stays away,
and when it answers again. Ctrl+C ends the wait. `laws/LAWS.bend` states the
decision order, and `bend laws/PROOF.bend` checks it; the proof covers the
order, not the Rust.

## The exit code

The keeper reports one code to the shell.

| Code | Meaning |
| --- | --- |
| 0 | The keeper stopped after a child exit that asked for no restart. A relaunch that verified, and then an ordinary quit, reports 0. |
| 88 | The child armed an exit and the keeper did not relaunch it. The House held no claimable intent, or the intent was not this keeper's to claim. |
| 1 | The keeper refused or failed. It prints one sentence before it stops. A child code that is not one byte also reports 1, and so does an exit that did not arm while the House could not be asked. |
| other | The exact code of a child that asked for no restart. |

The keeper never reports 87. The 87 code is the child's request. The 88 code is
the keeper's answer that the request was not served, which the shell must not
read as success. A child that exits 88 by itself reports 88 too, because the
keeper reports the code of a child it did not relaunch.

## The config file

A room's config is `<room>/.omp/runtime/omp-keeper.json`. `athanor keeper ROOM`
finds it through the harness registry. `--config <path>` names it directly. The
file holds one JSON object.

| Field | Need | Meaning |
| --- | --- | --- |
| `ompLaunch` | yes | The literal omp command. The first entry is the program. |
| `workspace` | yes | The omp workspace path. The keeper asks about this workspace and starts omp in it. |
| `programRoot` | yes | The installed Athanor program root that holds `current.json`. |
| `stateRoot` | yes | The Athanor state root. The keeper exports it to every substrate child. |
| `capabilityPath` | one of two | The file that holds the keeper capability secret. |
| `capability` | one of two | The keeper capability secret, in the file itself. |
| `claimant` | no | The keeper principal name. Default `omp-keeper`. |
| `watchIntervalSecs` | no | Seconds between status asks while omp runs. Default 30. Use 0 to stop the asks. |

Example:

```json
{
  "ompLaunch": ["<omp-install-dir>/omp.exe"],
  "workspace": "<rooms-root>/<room>",
  "programRoot": "C:/Program Files/Solarisael/Athanor",
  "stateRoot": "<house-state-root>",
  "capabilityPath": "<rooms-root>/<room>/.omp/runtime/restart-capability",
  "watchIntervalSecs": 30
}
```

For a local House, deploy the release first. Then provision the first room:

```powershell
pwsh crates/omp-keeper/scripts/provision-local.ps1 `
  -RoomDir <rooms-root>/<room> `
  -OmpProgram <npm-global-dir>/omp.cmd
```

The script provisions four operation secrets. It writes `omp-keeper.json` in
the room runtime directory. Start the printed keeper command instead of `omp`.

All rooms share the `omp-keeper` claim credential. Give each later room the
validated credential from an existing holder:

```powershell
pwsh crates/omp-keeper/scripts/provision-local.ps1 `
  -RoomDir <rooms-root>/<new-room> `
  -OmpProgram <omp-install-dir>/omp.exe `
  -SourceSecretPath <rooms-root>/<existing-room>/.omp/runtime/restart-capability
```

Provisioning preserves an existing authority. A missing or stale source causes
a refusal without a new shared key. Failed provisioning leaves other holders
valid. The capability script permits `-Rotate` only for room credentials.

The Host checks the claim and verification credentials before it records a
restart request. It checks them again before it permits the current session
to exit. Missing or stale credentials leave that session running.

Repair one existing holder with the capability script:

```powershell
pwsh substrate/provision-restart-capability.ps1 `
  -HolderDir <rooms-root>/<room>/.omp/runtime `
  -SourceSecretPath <rooms-root>/<valid-holder>/.omp/runtime/restart-capability
```

An installed release carries the same door in its keeper component:

```powershell
$root = "$env:ProgramFiles/Solarisael/Athanor"
$version = (Get-Content "$root/current.json" -Raw | ConvertFrom-Json).version
pwsh "$root/versions/$version/components/omp-keeper/provision-omp-keeper.ps1" `
  -RoomDir <rooms-root>/<room> `
  -OmpProgram <omp-install-dir>/omp.exe
```

Give exactly one capability field. The operator provisions the secret into the
row `restart.principal_capabilities`, principal `omp-keeper`, operation class
`restart_claim`. The keeper reads the secret at claim time. The secret stays out
of every log line, every error message, and every debug print.

Name the program file with its extension in `ompLaunch`, not a bare shell word:
the keeper starts a program, and no PATHEXT search happens for it. A `.cmd` or
`.bat` shim — which is what an npm-installed `omp` is — is a valid entry and
needs no shell of your own. Rust's process spawn hands a shim to the command
processor for you and escapes the arguments for it, so a path with spaces and
trailing flags both survive. `crates/athanor-install/tests/keeper_smoke.rs:550-565`
tests that with a real `.cmd` in a directory whose name has a space.

The `claimant` name must be a lowercase slug. This shape is the shape the
substrate accepts for a principal name.

## The handshake

The keeper speaks the substrate protocol over stdin and stdout. Every request is
one line: `{"protocol":1,"id":"1","method":"restart_status","params":{...}}`.
Every answer is one line that holds `result` or `error`.

| Method | When | Answer the keeper uses |
| --- | --- | --- |
| `restart_status`, workspace only | after every child exit, and on every watch tick | the pending intent, or none |
| `restart_status`, with `intentId` | on every verify watch poll | that one intent, in whatever state it reached |
| `restart_claim` | intent in `requested` or `exiting` | the claim token and the claim epoch |
| `restart_transition` | after the claim | the new state |

The state order is `requested -> exiting -> claimed -> relaunching -> verified`.
The adapter writes `exiting` without a token. The keeper claims from `exiting`,
or from `requested` when a crash left the adapter no time to arm. The keeper
transitions to `relaunching` with its claim token. A transition to `failed` also
carries the token and is legal from `claimed` or `relaunching`. The successor
session writes `verified`; the keeper never does.

Deadlines and refusals:

- Deadlines are instants, not stopwatches. `restart_status` publishes
  `exitingDeadlineAt` and `relaunchingDeadlineAt` as absolute RFC3339 times, and
  the keeper obeys those. A keeper that starts after the adapter already armed is
  therefore late on its first look, and acts on it.
- The keeper kills the omp child only when the intent says `exiting`,
  `requested_by_own_child` matches the SHA-256 digest of this child's
  `ATHANOR_KEEPER_INSTANCE_ID`, and the deadline has passed. The deadline is
  the published `exitingDeadlineAt`. When the House published no instant, the
  keeper uses a 60-second net (`EXITING_DEADLINE_SECS`). It counts that net
  from the moment of its own poll (`src/decide.rs:53-65`, `src/clock.rs:58-67`,
  `src/keeper.rs:964-982`).
- A relaunch attempt fails three ways: omp will not start, omp starts and the
  House never confirms it before `relaunchingDeadlineAt`, or the answers from
  the House stop making sense after the spawn. Every one of them kills the
  child. The keeper retries while the attempt count is below the House's
  `relaunch_attempt_limit`. Then it transitions the intent to `failed`
  (`src/keeper.rs:440-467`, `src/decide.rs:70-76`). The House owns that limit,
  not the keeper. A House that is only away fails nothing; see "An absent
  House".
- Each attempt enters `relaunching` again, because the intent row counts
  `relaunch_attempts` and mints a fresh `relaunchingDeadlineAt` on every
  `relaunching` transition. The retry runs inside the House's new window; the
  keeper never opens a second window of its own.
- The relaunching window has no net. When a window read fails or carries no
  instant, the deadline the House last published stands. Where the House has
  never named one, there is no window to wait inside and the attempt ends. A
  window the keeper invents is time the House never granted.
- The idempotency key for a claim is `<claimant>:claim:<intentId>`. A repeated
  claim for one intent carries the same key.
- `ompLaunch` is the base command and carries no session selector.
- `resume` appends `--resume <sessionId>` from the intent.
- `fresh` adds no selector after the adapter confirms a paper boat.

## The cutover pause

A native deployment writes `<stateRoot>/cutover/cutover.json` while it
replaces the release (`substrate/deploy-local.ps1`). While that marker exists:

- The keeper starts no substrate child. A held child gets EOF and exits.
  Every ask answers as an absent House, so the keeper waits as it does for any
  absent House (`src/session.rs`, `HouseLine::call`).
- The omp child continues to run. The pause never kills it.
- Within one child poll, the keeper writes `keeper-<pid>.json` beside the
  marker, once for each cutover id (`src/cutover.rs`). The deployment waits for
  that file from every running keeper and refuses a keeper without one.
- A marker that the keeper cannot read pauses the keeper but gets no
  acknowledgement, so that deployment refuses.

A keeper built before this pause ignores the marker. Quit its OMP session
before the deployment.

## The ceilings

- `# enough:` one keeper for each harness kind. One keeper process owns one omp
  child. Two keepers on one workspace fight for one intent.
- `# enough:` one request in flight. The keeper matches every answer to its own
  request id and never sends a second request first.
- `# enough:` one substrate child for each restart. The keeper starts it on the
  first ask, keeps it while its line holds, and replaces it when the line
  breaks. The release pointer is resolved again for every new child.
- The storm guard belongs to the House. The keeper holds no local restart count.
  It answers a `restart_storm` refusal, wherever in the loop it arrives, with one
  operator sentence and no retry.
- The keeper holds one local clock: the 60-second `exiting` net above. It uses
  that net only when the House published no `exitingDeadlineAt`
  (`src/keeper.rs:967-972`, `src/clock.rs:58-67`). The relaunch window and the
  attempt limit come from the House. `src/clock.rs` is the only place that
  parses an instant and asks whether it has passed.

## Tests

```
cargo test -p omp-keeper
```

The unit tests cover the config file, the substrate resolution in temporary
directories, the House clock, and the decision functions. The smoke tests
start the real keeper program against two fixtures and need no database:
`crates/athanor-install/examples/fake_omp.rs` is the child (it arms an exit, or
overstays on demand), and `crates/athanor-install/examples/fake_substrate.rs`
answers the wire. That fixture builds every answer from a real
`house_protocol::restart` struct and validates every request with the real
door's own `validate()`, so a request the House would refuse is refused in the
smoke too.
`FAKE_SUBSTRATE_AWAY` sends that House away for chosen asks, either as a
substrate that dies unanswered or as the `database` answer the real substrate
gives when its Postgres is gone. The smoke tests live in
`crates/athanor-install/tests/keeper_smoke.rs`. The lock test runs on Windows
only (`src/keeper.rs:190-213`).
