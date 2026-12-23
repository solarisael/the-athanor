# Athanor Bugs

One entry tracks one open defect.
Each entry separates verified source behavior, observed evidence, and remaining proof.
Closed and superseded defects from the 2026-10-04/05 logs live in [`docs/history/2026-12-23-bugs-closed.md`](./docs/history/2026-12-23-bugs-closed.md) and [`docs/history/2026-10-04-bugs-live-log.md`](./docs/history/2026-10-04-bugs-live-log.md).
Platform and design boundaries live in [`docs/LIMITATIONS.md`](./docs/LIMITATIONS.md).

### 1. Recall latency under session load needs post-fix live Insula proof (#80)

- **State**: Open (source fix landed; live multi-day verification pending)
- **Truth**: Commit `dac97ff` eliminated the 1–4.5 s Recall content-lane TOAST and `pg_trgm` bottleneck in `crates/akasha`. Earlier production Insula spans (386 calls over seven days on 2026-10-05) had shown a 1,704.9 ms mean and 4,163.3 ms p95.
- **Evidence**: Commit `dac97ff` (`perf(akasha): eliminate 1-4.5s Recall content-lane TOAST and pg_trgm wall (#80)`).
- **Proof owed**: Re-query live production Insula Recall spans across active sessions after deployment and confirm p95 stays bounded.

### 2. Host Presence Insula points record `host:<room>` instead of the session ID

- **State**: Open
- **Truth**: `host_insula_binding` sets `session_id` to `format!("host:{}", config.room)`. `presence_point` emits Host-side Presence Insula points with that static binding instead of the active session ID.
- **Evidence**: `crates/host/src/server.rs` (`host_insula_binding`, lines 174–182; `presence_point`, lines 1249–1263).
- **Proof owed**: Emit Host-side Presence Insula points carrying the real session ID and verify them in a live session trace.

### 3. Long sessions degrade identity and context quality

- **State**: Open
- **Truth**: No accepted long-session compaction corpus verifies that voice, identity invariants, and bounded context stay intact across repeated compactions.
- **Evidence**: `docs/history/2026-10-04-bugs-live-log.md`.
- **Proof owed**: Run a repeatable long-session compaction eval corpus and measure retained identity invariants and irrelevant-context growth.

### 4. Lesson triggers misfire during real conversations

- **State**: Open
- **Truth**: Approved TTSR rules pass to OMP, but no positive and negative conversation corpus measures trigger false-positive and false-negative rates.
- **Evidence**: `docs/history/2026-10-04-bugs-live-log.md`; `adapters/omp/house-proof/lesson-ttsr.ts`.
- **Proof owed**: Evaluate a labeled positive and negative conversation corpus through the native lesson bridge and record error rates.

### 5. OMP adapter tests differ across machines

- **State**: Open
- **Truth**: The `adapters/omp` test suite previously passed on Windows (280 tests under isolated run) while failing 39 tests on another machine. The environment-dependent test clusters remain unreconciled.
- **Evidence**: `docs/history/2026-10-04-bugs-live-log.md`; `adapters/omp/package.json`.
- **Proof owed**: Run the canonical hermetic test command on both Windows and Linux and either make every test pass identically or declare explicit platform requirements.

### 6. Installed OMP loader hardcodes `windows-x64` and `USERPROFILE`

- **State**: Open
- **Truth**: The installed OMP loader rejects any native release manifest whose `platform` is not `windows-x64` and throws when `USERPROFILE` is absent.
- **Evidence**: `adapters/omp/installed-loader.ts` (line 376 `windows-x64` check; line 590 `USERPROFILE` resolution).
- **Proof owed**: Support Linux manifest platforms and XDG home paths in `installed-loader.ts` and verify an installed OMP session startup on Linux.

### 7. Pulse hardcodes Windows `C:/ProgramData/Solarisael/Athanor` paths

- **State**: Open
- **Truth**: Both the Bun web proxy and the Rust desktop proxy read hardcoded `C:/ProgramData/Solarisael/Athanor` paths. `gui-desktop` also falls back to `C:/Program Files/Solarisael/Athanor/bin/athanor.exe`.
- **Evidence**: `gui-prototype/serve.ts` (lines 15–16); `gui-desktop/src/main.rs` (lines 91, 99, 107).
- **Proof owed**: Resolve runtime config, secrets, and executable paths via `InstallLayout` / XDG rules and verify Pulse starts cleanly on Linux.
