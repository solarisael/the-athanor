# House MCP

House MCP is a stdio MCP server that exposes Athanor House organs to any MCP harness.
The historical design plan is [2026-12-23-HOUSE_MCP.md](../../docs/history/2026-12-23-HOUSE_MCP.md).

The server declares no tool schemas of its own.
It runs `registerSolarisaelTools` from `adapters/omp/house-proof/tools.ts` against a small capture shim.
It then exposes 50 of the 63 registered tools with identical names, descriptions, and Zod schemas.
The remaining 13 tools require OMP state and stay excluded.

Shared Host bootstrap lives in [adapters/core](../core/README.md).
This package imports `resolveHostEnvironment`, `openHouseSession`, `resolveRoom`, `readOrgans`, `toolContext`, `StartupRefusal`, and `errorText` from `adapters/core/src/index.ts`.

## Install

This package is not part of a root workspace.
Install its dependencies once before launch:

```sh
cd adapters/house-mcp
bun install
```

## Run

Start the server from a provisioned room directory, or pass `ATHANOR_CLIENT_ROOM_DIR`:

```sh
ATHANOR_CLIENT_ROOM_DIR=~/.local/state/athanor/rooms/<room> bun adapters/house-mcp/src/server.ts
```

- **Room.** `resolveRoom` reads `ATHANOR_CLIENT_ROOM_DIR` first. Without that variable, the launch directory must be a provisioned room directory with `.athanor-room.json`. If no room resolves, the server refuses to start.
- **Host.** `resolveHostEnvironment` requires `ATHANOR_HOST_TOKEN` and `ATHANOR_HOST_HOUSE_ID`. Without `ATHANOR_HOST_URL`, it defaults to `ws://127.0.0.1:8787`. It reads each key from the first source that supplies it:
  1. Environment variables: `ATHANOR_HOST_TOKEN`, `ATHANOR_HOST_HOUSE_ID`, and `ATHANOR_HOST_URL`.
  2. `~/.omp/agent/athanor/client.json` (format `2`), if present. This file also sets `ATHANOR_STATE_DIR`.
  3. The Linux data root: `$ATHANOR_DATA_ROOT`, then `$XDG_STATE_HOME/athanor`, then `~/.local/state/athanor`. `host.token` stores the token, and `config/runtime.json` stores `hostPort` and `houseId`.
- **Session.** `openHouseSession` mints one `mcp-<uuid>` session per process and registers it as the room's top-level session. Docket writes and Presence settlement require this registration.
- **Instructions.** `readOrgans` loads `<houseDir>/ORGANS.md` into the MCP `initialize` result. If that file is missing or empty, the server starts without instructions and logs a warning to stderr.
- **Transport.** Stdout carries only JSON-RPC frames. Diagnostic logs write to stderr.

## Configure an MCP harness on Linux

Warning: Do not put `ATHANOR_HOST_TOKEN` in harness configuration files.
On Linux, the server reads Host keys directly from the data root.

1. Install dependencies as shown in [Install](#install).
2. Add the server to your harness. For Claude Code, run this command and replace `<room>` with the room key:

   ```sh
   claude mcp add --transport stdio athanor-house \
     --env ATHANOR_CLIENT_ROOM_DIR="$HOME/.local/state/athanor/rooms/<room>" \
     -- bun "$HOME/Projects/the-athanor/adapters/house-mcp/src/server.ts"
   ```

Adjust the repository path if your checkout lives elsewhere.
For any other stdio MCP harness, use these values:

| Field | Value |
|---|---|
| Transport | `stdio` |
| Command | `bun` |
| Arguments | `/path/to/the-athanor/adapters/house-mcp/src/server.ts` |
| Environment | `ATHANOR_CLIENT_ROOM_DIR=/home/<you>/.local/state/athanor/rooms/<room>` |

If the harness cannot locate `bun`, use the full path from `command -v bun`.

Equivalent `.mcp.json` entry:

```json
{
  "mcpServers": {
    "athanor-house": {
      "type": "stdio",
      "command": "bun",
      "args": ["/path/to/the-athanor/adapters/house-mcp/src/server.ts"],
      "env": {
        "ATHANOR_CLIENT_ROOM_DIR": "/home/<you>/.local/state/athanor/rooms/<room>"
      }
    }
  }
}
```

Test startup outside a harness with a minimal environment:

```sh
env -i HOME="$HOME" PATH="$PATH" \
  ATHANOR_CLIENT_ROOM_DIR="$HOME/.local/state/athanor/rooms/<room>" \
  bun /path/to/the-athanor/adapters/house-mcp/src/server.ts
```

The server prints `ready on stdio` to stderr and waits for JSON-RPC input on stdin.
Press `Ctrl+D` to stop it.

One server process serves one room.
To give a harness access to two rooms, configure two separate server entries.
All subagents in one client share that server's single session ID.

## Exposed MCP tools (50 of 63)

`registerSolarisaelTools` registers 63 House tools.
House MCP exposes these 50 tools across 8 organ families:

| Organ family | Count | Exposed tools |
|---|---:|---|
| Core memory, canon, and Orihon | 8 | `orihon`, `recall`, `canon_read`, `canon_write`, `remember`, `thread_memories`, `unthread_memories`, `amend_memories` |
| Lessons and design docs | 5 | `lessons`, `update_lesson`, `delete_lesson`, `design_doc`, `design_doc_write` |
| Session, room, boats, Anamnesis, and Recall policy | 7 | `room_state`, `set_room_state`, `sleep`, `wake`, `anamnesis`, `anamnesis_write`, `recall_policy` |
| Routing and spellbooks | 3 | `house_lane_status`, `familiar_status`, `spellbook_write` |
| Spells | 8 | `spell_list`, `spell_upsert`, `spell_tier_chains`, `spell_tier_chain_upsert`, `spell_cast_record`, `spell_casts`, `spell_eval_record`, `spell_eval_latest` |
| GIGA | 7 | `giga_candidate_list`, `giga_health`, `giga_queue_maintenance`, `giga_review`, `giga_promote_memory`, `giga_promote_coding_lesson`, `giga_promote_project_lesson` |
| Hallway | 7 | `hallway_create`, `hallway_join`, `hallway_post`, `hallway_knock_policy`, `hallway_knock`, `hallway_read`, `hallway_inbox` |
| Docket | 5 | `quest_post`, `quest_board`, `quest_claim`, `quest_report`, `quest_evidence` |

Two exposed tools have reduced behavior compared to OMP:

- `orihon` has no judgment credential because MCP has no OMP model registry. A search returns candidates with selection `unavailable: credential_unavailable`. Read a candidate by `turnNo`.
- `sleep` writes the paper boat through the Host. No OMP compaction handoff runs after it.

## OMP-only tools (13 excluded)

`OMP_ONLY_TOOLS` in `src/server.ts` excludes 13 tools that depend on OMP runtime state:

| Tool | Exclusion reason (`OMP_ONLY_TOOLS`) |
|---|---|
| `zoom` | Reads OMP transcript files through `ctx.sessionManager`. |
| `date` | Reads timestamps for OMP's live `<chat>` view IDs. |
| `unfold` | Expands OMP's live `<chat>` view entries. |
| `house_model_default` | Needs the OMP model registry and `pi.setModel`. |
| `house_dispatch` | Builds OMP task-tool packets and relies on OMP worker enrollment. |
| `familiar_dispatch` | Builds OMP familiar task-tool packets. |
| `house_routing_mode` | Controls OMP per-turn worker-routing injection. |
| `kitten_lineage_status` | Reports in-process OMP diagnostics. |
| `home_resources` | Needs an OMP home attachment. |
| `home_resource_write` | Needs an OMP home attachment. |
| `house_sessions` | Needs an OMP home attachment. |
| `session_control` | Issues agent and session controls from an OMP attachment. |
| `request_restart` | Restarts the OMP process. |

## Test

Run the test suite from `adapters/house-mcp`:

```sh
cd adapters/house-mcp
ATHANOR_CLIENT_ROOM_DIR=~/.local/state/athanor/rooms/<room> bun test
```

The suite contains two test files:

- `tests/host-environment.test.ts` checks `resolveHostEnvironment` source precedence using temporary files and an injected environment. It requires no running Host.
- `tests/house-mcp.test.ts` runs read-only and refusal checks against the live Host. Without `ATHANOR_CLIENT_ROOM_DIR`, this file skips cleanly.
