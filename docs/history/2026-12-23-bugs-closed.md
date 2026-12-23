# Closed and Archived Bugs (2026-12-23)

This archive collects the 26 fixed or obsolete entries removed from [`BUGS.md`](../../BUGS.md) during the 2026-12-23 documentation audit.
Entries retain their original numbering from the 2026-10-04/05 `BUGS.md` log and cite the proving commits or source files.
Open defects remain in [`BUGS.md`](../../BUGS.md).

## Archived entries

| Original # | Defect summary | Resolution & proving code / commits |
|---|---|---|
| 2 (plane) | OMP keeper did not provide a working restart and resume plane | Fixed and live-proven. Rooms launch via `athanor keeper`, and armed exits resume with `omp --resume <session_id>` (`crates/omp-keeper/src/keeper.rs`, `adapters/omp/house-proof/restart-door.ts`). The separate Presence Insula `host:<room>` sub-defect stays open in `BUGS.md`. |
| 6 | Rescue-tool backup ran with no credentials on Windows | Fixed and isolated-proven on 2026-10-05 for legacy vault scripts outside this repository (`house/substrate/backup_runner.py`). Obsolete for this repository's native release payload. |
| 7 | Host receipt bridge stayed degraded after a broker restart | Fixed in `ad5ec25` and proven on installed image in `011c186`. Retired-client callbacks no longer overwrite current bridge health, and the Host rebuilds its receipt consumer after reconnection. |
| 8 | Deploy driver reported failure after a landed install | Fixed and live-proven. `substrate/deploy-local.ps1` installs the adapter before Doctor and retries health proof three times; pinned by `installer/native-release-contract.test.ps1`. |
| 9 | Mechanics observatory category row overflowed its column | Fixed and live-proven in `gui-prototype` CSS (verified at 1440×1000 and 390×844). |
| 10 | Pulse trace drawer had no operator-reachable trace | Fixed and live-proven. Host exposes `/athanor/v1/insula/spans` (`crates/host/src/insula.rs`), and Pulse exposes `/live/insula/spans` (`gui-prototype/live-routes.json`). |
| 11 | Durable write backup left no receipt | Fixed and live-proven. Write receipts include a `backup` field (`crates/protocol/src/lib.rs`). |
| 12 | Durable-write file backup reported "program not found" on Windows | Fixed and live-proven. `resolve_pg_tool` in `crates/akasha/src/backup.rs` probes candidate paths in order and records the chosen route. |
| 13 | Numeric memory IDs did not resolve through Recall | Fixed and deployed. Live checks and `recall_reference_integration` pass for exact IDs, room scope, and absent IDs. |
| 14 | Manual Recall clipped selected records | Fixed and live-proven. Manual Recall returns full body separately from excerpt (`adapters/omp/house-proof/recall.ts`). |
| 15 | Weighty House canon clipped during reorientation | Fixed and live-proven. Exact canon preserves up to the 6,000-character ceiling with explicit truncation marks beyond it. |
| 16 | Hallway root Knock could not be created through OMP tool | Fixed in native protocol and OMP tool schema (`adapters/omp/house-proof/tools.ts`, `crates/origami/`). Omitted `parentKnockId` creates a root Knock. |
| 17 | Child Knock replaced an omitted inherited budget | Fixed in native protocol and OMP tool forwarding (`crates/origami/`, `0031_hallway_knock_turns.sql`). Omitted child budgets inherit the parent budget. |
| 18 | Chat returned an empty response before completion | Fixed and live-proven. `adapters/omp/house-proof/chat.ts` settles chat turns at `agent_end` on the first settled chat-origin answer. |
| 19 | Windows service could wedge permanently in pending state | Fixed and live-proven. `crates/athanor-install/src/supervisor.rs` and `service.rs` start children sequentially and stop started children if any child exits before readiness. |
| 20 | Design catalogue same-identity supersession failed | Fixed in `ec7b1df` and `07e7bc7` (`crates/akasha/src/lesson/design/write.rs`). Same-identity `design_doc_write` retires the predecessor and inserts the successor in one transaction. |
| 21 | Presence refused to reopen after sleep | Fixed and live-proven. `crates/host/src/presence.rs` implements get-or-create Presence sessions backed by PostgreSQL (`0030_presence_sessions.sql`). |
| 22 | Presence lifecycle and authority seams | Implemented across Host, AKASHA, Summoning, and OMP (`crates/host/src/presence.rs`, redesigned in `09e5e55`). Long-session quality tracking stays in `BUGS.md` #3. |
| 23 | Pulse proxies checked no Origin or Host header | Fixed in `c67f767` and live-proven. Both `gui-prototype/serve.ts` and `gui-desktop/src/proxy.rs` enforce loopback Host and Origin checks. |
| 24 | Chat ring lost on Host restart | Fixed in `crates/host/src/chat.rs` and `bfc7fd0`. Atomic room-local checkpoints persist the bounded ring, sequence, and drafts outside the room runtime lock. |
| 25 | `LogConversation` wrote under a caller-chosen `room_dir` | Fixed in `5bf32cd` and `crates/host/src/server.rs`. The Host resolves paths against the configured room and refuses foreign directories before writing. |
| 26 | `serve.ts` comment claimed read-only while `chat/say` wrote | Fixed in `gui-prototype/serve.ts` header comments and route allow-list (`gui-prototype/live-routes.json`). |
| 27 | Pulse sediment accepted a client-chosen room filter | Fixed in `5bf32cd` and `crates/host/src/surface.rs`. Host memory reads enforce configured room plus House commons and reject foreign filters or IDs. |
| 28 | Restart resume stayed silent outside TUI mode | Fixed in `5bf32cd` and `adapters/omp/house-proof/restart-door.ts`. Non-UI outcomes print to stderr without corrupting JSON/RPC stdout. |
| 31 | Managed NATS broker lacked authentication | Fixed in `crates/athanor-install/src/installer.rs` and Delivery API 2 (`installer/dependencies.json`). Separate Host and AKASHA credentials enforce subject permissions and private reply prefixes. |
| 32 | Large OMP swarms flooded the parent with result envelopes | Fixed in `5bf32cd` and `8330935` (`adapters/omp/house-proof/swarm-delivery/`). Adjacent successful worker results compact in model context while retaining raw artifacts via `agent://` links. |
