# The Athanor — OMP adapter

This directory contains the OMP adapter for [The Athanor](../../README.md).
Adapter version `0.10.0` targets Host API `3` (`protocol::HOST_API_VERSION = 3`).
The WebSocket envelope uses schema version `1`.
Database migrations run through `0053_spells.sql` (`0052_worker_lifecycle_admission.sql`, `0053_spells.sql`), and `hearth::SUBSTRATE_SCHEMA_VERSION` is `51`.

The adapter connects [Oh My Pi](https://github.com/can1357/oh-my-pi) to the native Rust Host.
It registers 64 OMP tools: 63 House tools in `house-proof/tools.ts` (`registerSolarisaelTools`) plus `worker_notebook` in `house-proof/worker-lifecycle.ts`.
It does not start substrate child processes or write shared room state directly.

## Documentation

| Document | Purpose |
|---|---|
| [INSTALL.md](../../INSTALL.md) | Installation, update, rollback, verification, and removal |
| [USAGE.md](../../USAGE.md) | Daily use and public tools |
| [IDENTITY_GUIDE.md](../../IDENTITY_GUIDE.md) | Room identity |
| [Architecture](../../docs/ARCHITECTURE.md) | Runtime ownership and installed layout |
| [Evidence](../../docs/EVIDENCE.md) | Exercised contracts and verification limits |
| [Row Renderers](./house-proof/row-renderers/README.md) | Custom card renderers and keeper surface census |
| [Orihon for OMP](./house-proof/orihon/README.md) | Orihon capture, replay, and live fold contract |

## Ownership

| Owner | Responsibilities |
|---|---|
| OMP adapter | Tool registration, workspace observation, event translation, two-channel context injection, TTSR bridge, and row rendering |
| OMP adapter | Model selection, account-pool preflight, boat door, handoff, abort, and the restart exit action |
| Host | Room-state mutation, prompt directives, and the derived spirit header |
| Host | Lesson selection, Recall policy, shared judgments, Presence, and context preparation |
| Host | Durable context caches, identity invalidation, and Recall diagnostic export |
| Host | Chat selection, answer ownership, Knock deadlines, and the boat safety margin |
| Host | Native organ execution, GIGA worker lifetime, Orihon folding, and retention lifetime |
| Native domain libraries | Storage, validation, authorization, backups, and transaction rules |

The Host derives room paths and sender identity from its configuration and room state.
Organ parameters cannot override those fields.

Explicit House target scope (`OrganTargetScope::House`) is permitted only for these 11 operations:
`canon_read`, `canon_write`, `remember`, `thread_memories`, `unthread_memories`, `amend_memories`, `spell_list`, `spell_upsert`, `spell_tier_chains`, `spell_tier_chain_upsert`, and `spell_casts`.
Docket and restart operations keep their native capability checks.

## Programmatic tool results

OMP exposes structured organ results through `receipt.details.xdev.inner` in Eval.
Read this object instead of parsing formatted display text.

```javascript
const receipt = await tool.write({
  i: "Reading exact lesson body",
  path: "xd://lessons",
  content: JSON.stringify({ type: "coding", ids: [9], limit: 1 }),
});
const result = receipt.details.xdev.inner;
if (!result.ok) throw new Error(JSON.stringify(result));
const lessons = result.lessons;
```

Use the `:raw` selector when reading a worker's JSON output.
Parse only output whose declared format is JSON.

```javascript
const receipt = await tool.read({ i: "Reading worker JSON", path: `agent://${agentId}:raw` });
const result = JSON.parse(receipt.text);
```

## Entry points and installed layout

`index.ts` registers the extension hooks and tools.
`hygiene.ts` supplies OMP-specific guards.
The native installer registers `bin/athanor-omp-loader.ts` in OMP's extension list (`crates/athanor-install/src/omp.rs`).

The loader reads `%USERPROFILE%/.omp/agent/athanor/client.json`.
It verifies release pointers, manifests, compatibility fields, file sizes, and SHA-256 digests before importing either entry point.
It refuses unsafe paths, invalid room keys, foreign platforms, missing entry points, and incompatible components.

The component pointer selects `components/omp-adapter/versions/<releaseId>`.
Each native release carries a fallback component payload.
The loader projects the state root, House ID, Host token, and Host URL into the environment.
An explicit environment variable overrides the projection.

The loader checks scoped Host health and `hostApi` at startup and every 30 seconds.
An absent Host logs a warning.
An incompatible `hostApi` refuses to load the component.

Every Host attach passes the loader's reconnect gate.
While `<state root>/cutover/cutover.json` exists, the gate refuses attach and keeps the session disconnected.
After the marker disappears, the gate reloads release metadata and client credentials.
Changed compatibility fields, House ID, or state root require an OMP restart and stop background timers.

## Host transport

Commands use authenticated loopback WebSockets at `/room/<room>/athanor/v1/ws`.
Each command opens a socket, sends one envelope, matches the correlated reply, and closes the socket.
Insula observations and vitals use authenticated Host HTTP endpoints.

The Host URL must use `ws:` on `127.0.0.1`, `localhost`, `::1`, or `[::1]`.
Remote hosts and `wss:` are not supported by this adapter.

| Command | Purpose |
|---|---|
| `athanor.room.state` | Read, patch, or apply authorized prompt directives |
| `athanor.organ.call` | Execute a closed native organ operation |
| `athanor.context.lesson_plan` | Refresh native lesson rules before context preparation |
| `athanor.context.prepare` | Prepare or replay the current turn's context |
| `athanor.judgment.run` | Execute an approved native judgment |
| `athanor.lifecycle.plan` | Decide shared lifecycle policy from normalized observations |
| `athanor.routing.*` | Inspect lanes, familiars, spellbooks, and dispatch packets |
| `athanor.shell.conversation_log` | Capture conversation windows and GIGA turns |

The organ operation list is closed in `crates/protocol/src/organ.rs`.
Read-only calls cancel when the client disconnects.
Dispatched writes retain definitive execution and report `outcome_unknown` if the reply is lost.

## Two-channel cache-safe context injection

The adapter delivers Host context through two cache-safe channels (`house-proof/session-context.ts` and `index.ts`).
It never splices Athanor blocks inside `pi.on("context")`, because per-call message re-splicing invalidates provider prompt caches.

- **Channel 1 (`system_prompt_appendix`).** The adapter freezes the Host's `system_prompt_appendix` by hash per session. In `before_agent_start`, it appends the appendix after OMP's `<project-context>` segment while preserving OMP's segment array. On idle wakes (chat-say, knock, restart, after-handoff) and handoff, `before_provider_request` acts as an idempotent backstop across Anthropic, OpenAI Responses, Google, and OpenAI Completions wire shapes. Compaction summarizer and advisor payloads are skipped.
- **Channel 2 (`turn_message`).** On native user turns, `before_agent_start` emits one persisted `athanor-turn-context` custom message (`display: false`, `attribution: "agent"`). On idle wakes that bypass `before_agent_start`, `pi.on("context")` stages the turn message and `before_provider_request` attaches it once to the outgoing turn. Both paths emit only when `turn_message` is non-empty and its hash differs from the last delivered hash.
- **Context hook role.** `pi.on("context")` handles only worker lesson sync and idle wakes that bypassed `before_agent_start`. It always returns `undefined` and never mutates the message array.

The automatic context hook uses a 20-second budget (`AUTOMATIC_CONTEXT_IO_TIMEOUT_MS`).
If preparation times out or fails, the adapter warns the keeper through a UI toast and activity widget.
It clears pending Presence settlement and lets the turn continue.

Compaction, session switch, branch, tree, and shutdown invalidate the cached appendix and turn-dedup state.
Room identity changes invalidate derived context and retire the previous Presence contract.
`EMBODY` updates `embodiedSpirit`, not `agentName`, and preserves manual prose below the generated spirit header.

## Questions while OMP is working

With OMP 19.8.12 and `steeringTarget: aside`, a question asked during work inherits the room and the current conversation. In fold mode the aside uses the prepared view, never the raw history in its place. If the view is unavailable, the side request stops; OMP controls whether the original message returns to the editor or goes to the main turn.

The adapter looks up the question in Recall unless automatic Recall is disabled or the policy is Quiet. A failed lookup leaves the inherited context intact. OMP still limits side tools to `read`, `grep`, and `glob`. Changes and other actions go through the main turn.

The session keeps the question and visible reply as quoted history. Orihon records them under the current page when capture is enabled. A delivered steer is a separate record. The adapter does not copy raw tool results, Recall packets, or unfinished replies into this history. Manual `/btw` stays in OMP's own side history and does not trigger this lookup or carry-back.

## Boat door and handoff door

`house-proof/boat-door.ts` ensures a top-level spirit casts its paper boat (`sleep`) before handoff compaction runs.

- **Triggers.** The door opens on `/handoff [focus]`. It also opens when an operator message arrives past the boat line, or when threshold auto-compaction fires mid-turn.
- **Boat line.** The adapter reads OMP's threshold through `ctx.getContextBreakdown().thresholdTokens` (`ompCompactionThreshold`) and asks the Host (`lifecyclePlan` action `boatLine`) for the boat safety margin.
- **Compaction veto.** In `session_before_compact`, threshold auto-compaction is cancelled once until the spirit casts `sleep`. Overflow compaction and manual `/compact` are not vetoed.
- **Tight-context relief.** During the boat turn only, `pi.on("context")` can set aside the oldest tool results with a placeholder so `sleep` fits. The full session history stays intact for the handoff summarizer.
- **Silent finish and handoff.** A `sleep` receipt ends the boat turn via `session.agent.abort` (`Symbol.for("pi-agent-core.terminal-tool-result")`). It then runs `session.compact(focus, { mode: "handoff" })` and releases held messages or sends `athanor-after-handoff`.
- **Customizable door lines.** Door text loads from `<houseDir>/handoff-door.md` with `<roomDir>/handoff-door.md` layered over it section by section (`## handoff`, `## near limit`, `## compaction`, `## after`). `{spirit}` expands to the spirit nickname.

A prior `sleep` receipt for the same conversation and work origin satisfies the next handoff automatically.
New operator work invalidates the receipt, and committed compaction consumes it.

## Custom OMP and Tern row renderers

`house-proof/row-renderers/index.ts` registers custom `pi-tui` card renderers via `pi.registerMessageRenderer` for all 7 displayed `athanor-*` session rows:

| `customType` | Emitter | Purpose |
|---|---|---|
| `athanor-omp-watch` | `house-proof/omp-watch.ts` | Red OMP compat watch alert with clickable quest link |
| `athanor-boat-before-handoff` | `house-proof/boat-door.ts` | Paper boat prompt before handoff compaction |
| `athanor-after-handoff` | `house-proof/boat-door.ts` | Post-handoff continuation bar |
| `athanor-chat-say` | `house-proof/chat.ts` | Operator message delivered from the chat surface |
| `athanor-hallway-knock` | `house-proof/knock.ts` | Incoming authorized Hallway Knock summary |
| `athanor-restart-continuation` | `house-proof/restart-door.ts`, `house-proof/session.ts` | Verified self-restart continuation card |
| `athanor-worker-lifecycle-notice` | `house-proof/worker-lifecycle.ts` | Worker retirement or settlement-failure card |

Renderers never mutate stored `message.content`, so the spirit, `turn-origin.ts`, and Orihon read unchanged text.
`tests/row-renderers.test.ts` fails if a new displayed `athanor-*` row lacks a renderer.
See [row-renderers/README.md](./house-proof/row-renderers/README.md) for the full surface census.

## Spell agent generator and spell tools

`house-proof/spell-agents.ts` generates OMP agent markdown files from portable Git spell specs (`spells/<id>/spell.json`) and resolved PostgreSQL `spell_tier_chains` bindings.

- **No hardcoded models in Git.** Portable specs declare kebab-case tier slugs. Concrete provider/model chains inject only when generating agents.
- **Strict validation.** `validateSpellRoleConfig` and `generateSpellAgents` enforce slug rules, `realpathSync` prompt containment inside `spellDir`, and non-empty model chains. `map-reduce` roles permit only read-only tools (`read`, `grep`, `glob`, `find`, `ls`).
- **Atomic writes.** Generated `<spellId>-<role>.md` files write via temp file and atomic rename.

`house-proof/tools.ts` registers 8 spell tools backed by the Host:
`spell_list`, `spell_upsert`, `spell_tier_chains`, `spell_tier_chain_upsert`, `spell_cast_record`, `spell_casts`, `spell_eval_record`, and `spell_eval_latest`.

## Account-pool preflight

`house-proof/routing.ts` calls `checkAgentAccountPool` (`house-proof/account-pool-preflight.ts`) before `dispatchHouse` returns a spawn packet.

It reads `task.agentAccountPools` from `<agentDir>/config.yml` (`PI_CODING_AGENT_DIR` or `~/.omp/agent`) and resolves the agent's primary provider from `task.agentModelOverrides` or agent frontmatter.
It then inspects `auth_credentials` and `auth_credential_blocks` in `<agentDir>/agent.db` (read-only).
If every pinned OAuth account for that provider is missing, disabled, or blocked, dispatch refuses immediately.
The refusal gives repair steps instead of spawning a worker that fails after launch.

## Orihon live fold mode

`installOrihon` (`house-proof/orihon/index.ts`) captures OMP session entries into the room book, and `installOrihonTurns` (`house-proof/orihon/turn.ts`) manages live `fold` sessions.

- **Commands.** `/orihon status`, `/orihon off`, `/orihon log`, `/orihon fold local MODEL:TAG`, and `/orihon fold hosted [@role|provider/model]` control session mode and save the spirit default.
- **Live view replacement.** In `fold` mode, each agent loop captures records before the turn frontier and requests `orihon_turn` within 25 seconds. It replaces prior history with the persisted chat view and standing OMP notices. If the view is not ready, the adapter refuses the request visibly instead of sending raw history.
- **Read tools.** `orihon` stays active in all modes. `syncOrihonLiveTools` enables `zoom`, `date`, and `unfold` only in `fold` mode. Sync runs only on attach or mode change to protect tool-definition prompt caching.

See [orihon/README.md](./house-proof/orihon/README.md) for the full provenance and live-turn specification.

## Judgments and credentials

Rust owns Recall reranking, lesson sieving, mode proposals, and turn verdicts.
Room grants remain opt-in, and native packet checks run before any remote provider call.

- **`jevRecall`.** Requires `purpose: "recall-rerank"` and `allowPrivateRecallPackets: true`. Conversation-aware planning also requires `allowPrivateConversationPackets: true`.
- **`jevGiga`.** Separate room-marker grant requiring `purpose: "giga-classify"`, `allowPrivateConversationPackets: true`, and `policyRevision`. Contextual classification also checks the `jevRecall` grant.
- **Transient credentials.** OMP resolves a Typesafe credential only when a native plan requires one. Credentials never enter context caches, receipts, or diagnostic exports.
- **Commands.** `/jev-recall`, `/jev-lessons`, `/jev-shadow`, and `/insula` display session receipts and Host vitals. Mode commands from `MODE_COMMANDS` adjust session Recall mode.

`evals/recall-eval.ts` scores native presented evidence over disposable Host sessions.

## Environment and room inputs

| Input | Meaning |
|---|---|
| `ATHANOR_HOST_URL` | Loopback Host address; default `ws://127.0.0.1:8787` |
| `ATHANOR_HOST_TOKEN` | Required Host bearer token |
| `ATHANOR_HOST_HOUSE_ID` | Required House identity |
| `ATHANOR_STATE_DIR` | Installed state projection for operator and native commands |
| `USERPROFILE` | Required by the installed Windows loader |
| `PI_CODING_AGENT_DIR` | Optional OMP agent directory override used by account-pool preflight |
| `ATHANOR_REPLAY_MODE` | Value `1` disables conversation, Orihon, and GIGA capture |
| `ATHANOR_DISABLE_AUTO_RECALL` | Value `1` disables automatic Recall |
| `ATHANOR_GIGA_ENABLED` | Value `1` requests GIGA capture |
| `ATHANOR_HIPPOCAMPUS_ENABLED` | Value `1` requests GIGA classification when GIGA is enabled |
| `ATHANOR_GIGA_BATCH_TURNS` | Host startup setting; release threshold 1–64, default 8 |
| `ATHANOR_GIGA_BATCH_WAIT_SECONDS` | Host startup setting; oldest waiting age 1–3600 seconds, default 120 |
| `ATHANOR_GIGA_CONCURRENCY` | Host startup setting; active jobs per room 1–16, default 4 |
| `ATHANOR_RECALL_TELEMETRY` | Optional override for native Recall export (`.omp/runtime/recall-turns.jsonl`) |
| `ATHANOR_DISABLE_KITTEN_LINEAGE` | Controls task lineage diagnostics; does not disable worker lifecycle |
| `ATHANOR_ROOM_CAPABILITY` | Optional override for the room's Docket capability |
| `ATHANOR_KEEPER_INSTANCE_ID` | Set by the integrated keeper for Host instance registration |
| `ATHANOR_RESTART_VERIFY_CAPABILITY` | Optional override for the room's restart-verify capability |
| `ATHANOR_RESTART_INTENT_ID`, `ATHANOR_RESTART_SUCCESSOR_PROOF` | Keeper-supplied successor evidence |

## Lifecycle boundaries and worker notebooks

The Host owns chat selection, Knock deadlines, GIGA job durability, and Hallway pointer publication (`athanor.hallway.room.>`).
OMP performs message injection, interruption, and exit code `87` after native restart authorization.
See [crates/omp-keeper/README.md](../../crates/omp-keeper/README.md) for the keeper contract.

Children use their task packet and supplied lessons.
Automatic Recall stays off for subagents, including depth-zero children.
Only the explicit `memory-research` agent type permits manual Recall.

For an attached or launched House home, the adapter admits every worker task slot before reserving a batch (`worker-lifecycle.ts` and `worker-scope.ts`).
Each worker receives its wake, task notebook, and role lessons (`familiar-role:shared` plus role tag for named familiars).
Workers never receive room identity, room boats, Anamnesis, Hallway Bell, or Presence.

At 40% context usage (including cached tokens), a worker receives one wrap-up warning.
At 60%, only handoff completion is allowed, with two final provider requests remaining.
Compaction does not clear retirement.

The `worker_notebook` tool supports `read`, `append`, `inspect`, `accept`, `retained`, `dispose`, `successor`, and `repair`.
Use `tool.task` (not Eval's `agent()` or `workpool`) to spawn enrolled workers.
Adjacent successful gu results from one batch collapse into a compact list of `agent://` links (`house-proof/swarm-delivery/index.ts`), leaving failed, cancelled, mixed, and image-bearing results unchanged.

## Deployment and tests

Warning: Direct `bun run test` calls refuse live room configuration such as `ATHANOR_CLIENT_ROOM_DIR`.
Inside an active House session on Windows, run `pwsh -NoProfile -File deploy-local.ps1 -TestsOnly`.

Deploy matching native and adapter releases with `substrate/deploy-local.ps1`, then restart OMP to load new adapter code and tool schemas.
Never install this adapter against Host API `1` or `2`.

Run the adapter test suite from `adapters/omp`:

```sh
bun run test
```

Run the real-OMP cutover smoke:

```sh
bun run test:omp-cutover -- --omp <executable>
```

### OMP compatibility

Keep OMP's `snapcompact.systemPrompt` setting at `none` so operating instructions stay text.
Run the live OMP compatibility probe after any OMP upgrade or bridge change:

```sh
bun run test:omp-compat
```

Pass `--omp <executable>` to test a specific OMP binary, and `--timeout-ms <ms>` to change the 60-second timeout.
The probe runs one RPC process in a temporary home with no provider or Host calls.

The adapter relies on these OMP internals and extension seams, each verified in `compat/ttsr-probe.ts`:

| OMP surface | Used by | Probe check | Notes and alternatives |
|---|---|---|---|
| `ctx.getContextBreakdown().thresholdTokens` | context preparation, boat door | `compaction_settings` | Public context breakdown API; verified against configured threshold. |
| `AgentSession` from `pi.pi` (`getContextUsage`, `newSession`, `proposeHeadRefresh` or `refreshBaseSystemPrompt`) | lesson bridge, boat door, session exit | `api_surface`, `bridge_install`, `baseline_capture`, `refresh_rebuild` | Supports both `proposeHeadRefresh` and `refreshBaseSystemPrompt` (OMP 19.8.6 compat, `#134`). |
| `session.ttsrManager` (`addRule`, `getRules`, `checkDelta`, `checkSnapshot`, `checkAstSnapshot`) | native lesson rules | `rule_setup`, `*_filter`, `refresh_resync_*`, `new_session_*` | No public per-session registration API; `ttsr_triggered` fires only after match. |
| Manager constructor (`replaceRules`, `resetBuffer`) and `session.agent.state.tools` (`matcherEntries`, `matcherDigest`, `matcherPaths`) | block lesson guard | `block_guard_parts`, `block_guard_refusal`, `block_guard_clean` | `pi.getAllTools()` returns descriptions, not tool matcher instances. |
| `session.isStreaming`, `session.isCompacting`, `session.waitForIdle()`, `session.compact(focus, { mode: "handoff" })`, `session.agent.abort` | boat door | `boat_door_session` | `ctx.isIdle()` checks streaming only; `ctx.compact` returns no result. |
| `session.dispose()` | Host-driven session exit | `session_dispose` | `ctx.shutdown()` only requests exit in RPC mode. |
| `pi.events` channels `task:subagent:lifecycle` and `task:subagent:progress` | worker lifecycle | `subagent_channels` | Checked against OMP's exported channel constants. |
| `"x-omp-path": false` JSON schema metadata via `pi.arktype.withJsonSchema` | House tools invoked from foreign shell `cwd` | `foreign_cwd_house_tools`, `foreign_cwd_local_control` | Lets House tools run from foreign directories while local-path tools stay blocked. |
| `pi.registerMessageRenderer` and bundled `@oh-my-pi/pi-tui` (`jsx`, `isUiNode`) | custom session row cards | `message_renderers` | Verifies all 7 `DISPLAYED_ROW_TYPES` emit valid `UiNode` cards collapsed and expanded. |

### OMP compat watch

`compat/watch.ts` runs `test:omp-compat` and `test:omp-cutover` without an operator.
It runs on one Linux machine with systemd, from its own clone of this repository.
Each tick puts that clone at `origin/main`.
The watch runs both checks when the `omp` executable or `origin/main` changed after the last green receipt.
It runs both checks again on each tick while the last receipt is red.
It does not update OMP.

Install it on the machine that keeps the watch:

```text
git clone https://github.com/solarisael/the-athanor.git ~/.local/state/athanor/omp-watch/tree
cp ~/.local/state/athanor/omp-watch/tree/adapters/omp/compat/systemd/athanor-omp-watch.* ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now athanor-omp-watch.timer
```

The watch refuses to run from another checkout.
The service uses `bun` from `~/.bun/bin` and `omp` from `~/.local/bin`. It uses `git`, `gh`, and `ssh` from the system.
`gh` must be logged in, and `git` must fetch `origin` without a prompt.
The timer ticks each hour. Use `loginctl enable-linger` to let it tick while the operator is logged out.
To start a tick by hand, use `systemctl --user start athanor-omp-watch.service`.

Each run writes a receipt to `~/.local/state/athanor/omp-watch/receipts/`.
`latest.json` in the parent folder is the newest receipt.
A receipt records the time, the host, the OMP version, the commit, and each failed check.
If `XDG_STATE_HOME` is set, it replaces `~/.local/state` in these paths.

A red run opens one GitHub issue for each red streak. The title gives the OMP version and the commit.
While `latest.json` is red, the adapter adds one notice to each room session. The spirit reads it with the next turn.
A green run stops the notice. It does not close the issue.

If the House is on another machine, give the service the ssh host of that machine:

```text
systemctl --user edit athanor-omp-watch.service
```

```ini
[Service]
Environment=OMP_WATCH_HOUSE=<ssh host>
```

The watch then copies `latest.json` to `~/.local/state/athanor/omp-watch/` on that machine.
It sends a failed copy again on the next tick.

The service exits nonzero while the watch is red, while a copy is pending, or when `origin` does not answer.
`systemctl --user status athanor-omp-watch.service` shows the last result.
When `origin` does not answer, the watch writes no receipt and opens no issue.

## Platforms and other harnesses

Native contract tests and live proof results live in [Evidence](../../docs/EVIDENCE.md).
Adapter tests do not replace live Host, PostgreSQL, broker, and OMP checks.

The House runtime runs on Linux (`athanor-nix` / native Host) as well as Windows x64 installed OMP environments.
Other harnesses connect through [House MCP](../house-mcp/README.md) (stdio MCP organs), [Antigravity](../antigravity/README.md) (Level 2 lifecycle hooks), and [Adapter Core](../core/README.md).

The [July retrieval pilot](./evals/2026-07-22-room-retrieval-pilot.json) remains a historical exact-title calibration.
It does not prove current paraphrase precision or answer quality.

Licensed under Apache-2.0. Original project and design by Sol; see [NOTICE](../../NOTICE).
