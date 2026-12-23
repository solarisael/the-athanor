# Athanor Antigravity Adapter

`@solarisael/athanor-antigravity` is the Level 2 lifecycle hooks adapter for Google Antigravity (`#131`).
It injects House context at conversation start and on new user turns, and captures completed turns back to the Host.

## Relationship to House MCP and Adapter Core

- **Level 1 (organs):** [adapters/house-mcp](../house-mcp/README.md) exposes the 50 House MCP tools over stdio.
- **Level 2 (lifecycle):** This package adds automatic context injection and turn capture through Antigravity's hook system (`SessionStart`, `PreInvocation`, `Stop`).
- **Shared runtime:** [adapters/core](../core/README.md) provides Host environment discovery (`resolveHostEnvironment`), room resolution (`resolveRoom`), context preparation (`requestTurnContext`), conversation capture (`recordConversationTurn`), and atomic JSON state files (`readJsonState`, `writeJsonStateAtomic`).

## Lifecycle hooks (`src/hook.ts`)

Antigravity runs `bun adapters/antigravity/src/hook.ts` once per hook event with JSON on stdin.
Stdout is parsed strictly as protojson.
The adapter emits only `injectSteps` and `decision` keys so Antigravity never rejects the response.
Every error logs to stderr and fails open (`{}` for `SessionStart`/`PreInvocation`, `{"decision":"allow"}` for `Stop`).

| Hook event | Behavior |
|---|---|
| `SessionStart` | Resolves Host keys and room, saves conversation state, calls `requestTurnContext` (`freshConversation: true`, `deliverTurnMessage: true`, `automaticRecall: false`), and injects `system_prompt_appendix` plus the opening `turn_message` (such as Hallway bell) as one system message. |
| `PreInvocation` | Runs only on `invocationNum === 0` for a new user turn ID. Calls `requestTurnContext` with `nativeUser: true` and `automaticRecall` (unless disabled). Injects `turn_message`, and re-injects `system_prompt_appendix` only when opening (if `SessionStart` missed the Host) or when `system_prompt_appendix.hash` changes. |
| `Stop` | Reads the latest answered user turn from `transcriptPath`, skips duplicates already captured, sends the visible transcript window to `recordConversationTurn` (`source: "antigravity_stop"`), records `lastCapturedTurnId`, and returns `{"decision":"allow"}`. |

### Subagent filtering

`conversationOf` compares `conversationId` with `rootConversationId`.
When `rootConversationId` is present and differs from `conversationId`, the hook treats the run as a subagent and returns immediately without calling the Host.
Only the room's root conversation receives House context or captures turns.

### Transcript parsing (`src/transcript.ts`)

`readAntigravityTranscript` parses `transcriptPath` JSONL into visible user and assistant turns:

- Keeps `USER_INPUT` (`source: "USER_EXPLICIT"`) and `PLANNER_RESPONSE` (`source: "MODEL"`) records with non-empty text.
- Ignores hook injections (`SYSTEM_MESSAGE`), tool calls, tool outputs, and torn trailing JSONL lines.
- Strips `<USER_REQUEST>`, `<ADDITIONAL_METADATA>`, and `<USER_SETTINGS_CHANGE>` envelopes via `stripAntigravityUserWrapper`.
- Assigns deterministic IDs in the format `agy:<conversationId>:<role>:<step_index>:<sha256-16>`.

### Scratch state and appendix deduplication

The adapter stores per-conversation state atomically at `<artifactDirectoryPath>/scratch/.athanor-hook-state.json`.
It tracks `binding`, `operator`, `roomDir`, `lastTurnId`, `lastCapturedTurnId`, and `appendixHash`.

Repeating `system_prompt_appendix` on every turn breaks provider prompt caching.
After `SessionStart` or a recovering `PreInvocation` injects the appendix, the adapter saves `appendixHash`.
Subsequent turns omit the appendix unless the Host returns a different non-empty hash.

## Environment variables

| Variable | Effect |
|---|---|
| `ATHANOR_ANTIGRAVITY_PERSIST` | Set to `0` to send `persist: false` during `Stop` capture (observe without durable writes). |
| `ATHANOR_REPLAY_MODE` | Set to `1` to disable durable persistence during `Stop` capture. |
| `ATHANOR_DISABLE_AUTO_RECALL` | Set to `1` to disable automatic Recall in `PreInvocation`. |
| `ATHANOR_CLIENT_ROOM_DIR` | Optional room override; otherwise resolved from hook `cwd` or `workspacePaths[0]`. |
| `ATHANOR_GIGA_ENABLED`, `ATHANOR_HIPPOCAMPUS_ENABLED`, `ATHANOR_GIGA_PROJECT_KEY` | Forwarded to Host conversation capture by `adapters/core`. |

Host credentials (`ATHANOR_HOST_TOKEN`, `ATHANOR_HOST_HOUSE_ID`, `ATHANOR_HOST_URL`) resolve automatically through `adapters/core` from environment variables, `client.json`, or the Linux data root.

## Wire a room (`src/wire-room.ts`)

Use `wire-room.ts` to configure both House MCP and Antigravity hooks for a provisioned room:

```sh
cd adapters/antigravity
bun src/wire-room.ts <roomDir> [--repo-root <path>]
```

Or run via the package script:

```sh
bun run wire-room -- <roomDir>
```

What `wireRoom` does:

1. Verifies `<roomDir>/.athanor-room.json` names a valid room key and verifies that `adapters/house-mcp/src/server.ts` and `adapters/antigravity/src/hook.ts` exist under `--repo-root`.
2. Parses both existing config files before writing either one, so a malformed file causes no partial changes.
3. Atomically updates `<roomDir>/.agents/mcp_config.json` with `mcpServers["athanor-house"]` pointing to `adapters/house-mcp/src/server.ts` and `ATHANOR_CLIENT_ROOM_DIR`.
4. Atomically updates `<roomDir>/.agents/hooks.json` with the `athanor` hook entry for `SessionStart` (`25` s timeout), `PreInvocation` (`25` s timeout), and `Stop` (`35` s timeout).

Wiring is idempotent.
A second run writes identical bytes.
The script preserves existing non-Athanor MCP servers, unrelated hook groups, and user keys such as `"enabled": false` on `athanor`.
It removes stale Athanor hook entries from older checkouts.

## Test

Run the adapter test suite from `adapters/antigravity`:

```sh
cd adapters/antigravity
bun test
```

`tests/antigravity.test.ts` exercises transcript parsing, `SessionStart`, `PreInvocation`, `Stop`, `ATHANOR_ANTIGRAVITY_PERSIST=0`, subagent filtering, fail-open behavior, and idempotent room wiring against temporary rooms without calling a live Host.
