# The Athanor — OMP adapter

This directory contains the OMP component of [The Athanor](../../README.md).
Adapter version `0.10.0` requires Host API `2`.
The WebSocket envelope still uses schema version `1`.
The worker lifecycle requires database schema `34`.

The adapter connects [Oh My Pi](https://github.com/can1357/oh-my-pi) to the native Host.
It no longer starts substrate children or writes shared room state.
The native CLI remains available for administration and keeper operations.

## Documentation

| Document | Purpose |
|---|---|
| [INSTALL.md](../../INSTALL.md) | Installation, update, rollback, verification, and removal |
| [USAGE.md](../../USAGE.md) | Daily use and public tools |
| [IDENTITY_GUIDE.md](../../IDENTITY_GUIDE.md) | Room identity |
| [Architecture](../../docs/ARCHITECTURE.md) | Runtime ownership and installed layout |
| [Evidence](../../docs/EVIDENCE.md) | Exercised contracts and verification limits |

## Ownership

| Owner | Responsibilities |
|---|---|
| OMP adapter | Tool registration, workspace observation, event translation, context insertion, TTSR installation, and presentation |
| OMP adapter | Model selection, message injection, abort, compaction, handoff, and the restart exit action |
| Host | Room-state mutation, prompt directives, and the derived spirit header |
| Host | Lesson selection, Recall policy, shared judgments, Presence, and context preparation |
| Host | Durable context caches, identity invalidation, and Recall diagnostic export |
| Host | Chat selection, answer ownership, Knock deadlines, and the boat safety margin |
| Host | Native organ execution, GIGA worker lifetime, and retention lifetime |
| Native domain libraries | Storage, validation, authorization, backups, and existing transaction rules |

The Host derives room paths and sender identity from its configuration and current room state.
Organ parameters cannot replace those fields.
Explicit House targets remain available for `canon_read`, `canon_write`, `remember`, `thread_memories`, `unthread_memories`, and `amend_memories`.
Docket and restart operations retain their native capability checks.

## Programmatic tool results

OMP `18.12.3` exposes structured organ results through `receipt.details.xdev.inner` in Eval.
Use this object instead of parsing the display text.
The display text can contain line numbers or omit large sections.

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

Use the `:raw` selector when reading an agent's JSON output.
Parse only output whose declared format is JSON.

```javascript
const receipt = await tool.read({ i: "Reading worker JSON", path: `agent://${agentId}:raw` });
const result = JSON.parse(receipt.text);
```

The `:raw` selector removes display formatting.
It does not make arbitrary prose valid JSON.
OMP owns completion timing and full task artifacts.
The adapter changes only the model-context presentation described below.


## Entry points and installed layout

`index.ts` registers the source extension.
`hygiene.ts` supplies OMP-specific guards.
The native installer registers `bin/athanor-omp-loader.ts` in OMP's extension list.
The implementation lives in `crates/athanor-install/src/omp.rs`.

The loader reads `%USERPROFILE%/.omp/agent/athanor/client.json`.
It verifies release pointers, manifests, compatibility fields, file sizes, and SHA-256 values before importing either entry point.
It refuses unsafe paths, invalid room keys, foreign platforms, missing entry points, and incompatible components.

The component pointer selects `components/omp-adapter/versions/<releaseId>`.
Each native release also carries a fallback component payload.
The native manager is the only installed writer.

The loader projects the state root, House ID, Host token, and Host URL into the environment.
An explicit environment value takes precedence.
The loader does not project substrate executables or PostgreSQL tools into OMP.

The loader checks scoped Host health and its reported `hostApi`.
An absent Host produces a warning.
A running Host with an incompatible API produces a refusal before the component loads.
The health watch continues every 30 seconds.

Every Host attach after load passes the loader's reconnect gate.
This includes the automatic attach after the Host forgets an instance.
The gate refuses while `<state root>/cutover/cutover.json` exists, and the session stays disconnected.
After the marker is gone, the gate reads the installed release and the client projection again.
It refreshes a projected Host token and Host URL before the attach.
A changed compatibility field refuses the attach and names the required OMP restart.
A changed projected House ID or state root also requires a restart.
That refusal stops the session timers, so no background attach repeats it.
A changed adapter release with equal compatibility fields attaches; the process keeps the code it loaded.

## Host transport

Commands use authenticated loopback WebSockets at `/room/<room>/athanor/v1/ws`.
Each command opens a socket, sends its envelope, matches the correlated reply, and closes the socket.
Insula observations and vitals use authenticated Host HTTP endpoints.

The Host URL must use `ws:` with `127.0.0.1`, `localhost`, `::1`, or `[::1]`.
Remote addresses and `wss:` remain unsupported by this adapter.

The Host exposes these additional command families:

| Command | Purpose |
|---|---|
| `athanor.room.state` | Read, patch, or apply authorized prompt directives |
| `athanor.organ.call` | Execute a closed native operation |
| `athanor.context.lesson_plan` | Refresh native lesson decisions before context preparation |
| `athanor.context.prepare` | Prepare or replay the current turn's context |
| `athanor.judgment.run` | Execute an approved native judgment |
| `athanor.lifecycle.plan` | Decide shared lifecycle policy from normalized observations |

The organ operation list is closed in `crates/protocol/src/organ.rs`.
It excludes administrative migration and arbitrary process operations.
The Host and native CLI share domain execution code.

Clearly read-only calls cancel when their client closes.
Dispatched writes retain definitive execution.
A lost write response reports `outcome_unknown` and requires reconciliation before retry.

## Context and identity

OMP sends normalized turn facts, capability facts, and observed work evidence.
The Host refreshes lesson rules before context preparation, including replay and timeout paths.
OMP installs the returned rules into its TTSR manager.

OMP starts the automatic context timer before each model request. The 20-second limit applies to context preparation, not to model generation.
At turn end, Orihon starts a separate timer for each Host request when it sends the request.
If capture times out, Orihon keeps the last accepted checkpoint. A later capture resumes from that checkpoint.
Portable session requests have a separate 9-second limit. Heartbeats continue between turns.

The Host stores prepared turns under `<Host state directory>/context-turns/<digest>.json`.
It keeps at most 128 resident sessions.
Visible-turn pruning removes only turns that leave the supplied context window.
The Host keeps sent blocks byte-identical and tracks active Recall and Presence separately.
Retirement changes metadata, so old blocks remain historical text without becoming active again.
The adapter anchors the complete Host projection at the original turns.
An empty or failed refresh emits an empty working-set notice when preparation completes.
Context format 2 rebuilds obsolete stored context.
Only the Recall block displays retrieved topical evidence.
OMP stores mode notices in native session entries and restores their original bytes on retries and session reopen.
These entries contain no Recall or Presence cache.
If preparation fails or times out, the adapter retains known mode notices and removes unvalidated Host blocks.
That failure path can still interrupt the provider cache prefix.


Repeated requests reuse stable context bytes while the identity and native Presence contract remain valid.
Pending settlement information accompanies replay, so a resumed adapter can complete the contract.
An acknowledged contract does not become pending again.

Room identity changes invalidate derived context and retire the old active contract.
The new frame carries the same room's historical ledger without reassigning old receipts.
A missing native frame or contract also causes an explicit rebuild.
The response names the invalidation reason and retains bounded provenance.

`EMBODY` changes `embodiedSpirit`, not `agentName`.
The Host preserves the manual body below the generated spirit header.
Generated chat, Knock, restart, and worker input cannot apply implicit operator directives.

The adapter reads legacy turn files only for native adoption.
It never writes another legacy turn cache.
Unverified identity material and invalid Unicode produce an explicit rebuild.
The legacy file remains unchanged.

## Handoffs and paper boats

A successful `sleep` receipt satisfies the next compaction or handoff for the same conversation and work.
The adapter keeps this receipt even when no handoff gate is open.
New operator work invalidates the receipt, and a committed compaction consumes it.
A boat that finishes while the gate waits proceeds directly to handoff without another boat request.


## Judgments and credentials

Rust owns Recall reranking, lesson sieving, mode proposals, and turn verdicts.
The existing room grants remain opt-in.
Native packet checks precede external provider calls.

Recall planning can choose only among supplied, source-grounded plans.
It cannot generate query text or hypothetical memories.
The `jevRecall.grant` object requires `purpose: "recall-rerank"` and `allowPrivateRecallPackets: true`.
Conversation-aware planning also requires `allowPrivateConversationPackets: true` in that object.
Without the conversation grant, reranking uses the current request and authorized memory cards only.
Receipts report the context grant result, provider latency, and available request and response byte counts.

`evals/recall-eval.ts` accepts private case files and uses disposable Host sessions.
It replays preceding user turns before the evaluated request.
It scores native presented evidence, not a second retrieval call.
Missing gold labels remain unscored.
Its scope report describes the native room and House boundary; it does not claim to exercise scope overrides.

OMP resolves a Typesafe credential only when a native plan requires one.
Disabled, Laya-only, child-only, and valid replay paths do not request that credential.
The key remains transient and never enters a context cache, receipt, or diagnostic export.
An approved plan can request its local credential before a later packet receives a privacy refusal.

`jev-recall` and `jev-lessons` show completed-call coverage for the native room during the Host lifetime.
`jev-shadow` remains an OMP-side observation surface.
Its production installation has no eligibility provider and performs no semantic judgment.
`insula` shows the native observations.

GIGA classification uses the separate `jevGiga` room grant:

```json
{
  "mode": "active",
  "provider": "typesafe",
  "grant": {
    "purpose": "giga-classify",
    "allowPrivateConversationPackets": true,
    "policyRevision": "operator-approved-revision"
  }
}
```

Place this object under `jevGiga` in the room marker after the operator approves remote disclosure.
The Host rechecks the grant before each request. OMP supplies the Typesafe credential through normal authentication storage.
Missing or invalid classifier configuration leaves capture available and reports classification as unavailable.
Contextual classification also uses the existing `jevRecall` private-packet grant.
Without that grant, Jev receives no recalled records and sees an explicit context refusal.
The worker preserves the Host's operator scope. A local House uses its existing unbound scope.
Review unreviewed candidates and resurfaced `in_review` candidates before finalizing the paper boat.
Simple facts remain canon suggestions until an explicit authorized write accepts them.


## Environment and room inputs

| Input | Meaning |
|---|---|
| `ATHANOR_HOST_URL` | Loopback Host address; default `ws://127.0.0.1:8787` |
| `ATHANOR_HOST_TOKEN` | Required Host bearer token |
| `ATHANOR_HOST_HOUSE_ID` | Required House identity |
| `ATHANOR_STATE_DIR` | Installed state projection for operator and native commands |
| `USERPROFILE` | Required by the installed loader |
| `ATHANOR_REPLAY_MODE` | Value `1` disables capture and cannot change a shared GIGA producer |
| `ATHANOR_DISABLE_AUTO_RECALL` | Value `1` disables automatic Recall |
| `ATHANOR_GIGA_ENABLED` | Value `1` requests GIGA capture |
| `ATHANOR_HIPPOCAMPUS_ENABLED` | Value `1` requests classification when GIGA is enabled |
| `ATHANOR_GIGA_BATCH_TURNS` | Host startup setting; release threshold 1–64, default 8 |
| `ATHANOR_GIGA_BATCH_WAIT_SECONDS` | Host startup setting; oldest waiting age 1–3600 seconds, default 120 |
| `ATHANOR_GIGA_CONCURRENCY` | Host startup setting; active jobs per room 1–16, default 4 |
| `ATHANOR_RECALL_TELEMETRY` | Optional override for the native Recall export |
| `ATHANOR_DISABLE_KITTEN_LINEAGE` | Controls task lineage diagnostics; it does not disable the worker lifecycle |
| `ATHANOR_ROOM_CAPABILITY` | Optional override for the room's Docket capability |
| `ATHANOR_KEEPER_INSTANCE_ID` | Set by the integrated keeper; the session registers with the Host under this instance ID |
| `ATHANOR_RESTART_VERIFY_CAPABILITY` | Optional override for the room's restart-verify capability |
| `ATHANOR_RESTART_INTENT_ID`, `ATHANOR_RESTART_SUCCESSOR_PROOF` | Keeper-supplied successor evidence |

The adapter no longer loads `athanor.env` for substrate discovery.
`ATHANOR_SUBSTRATE_ROOT`, `ATHANOR_SUBSTRATE_EXE`, and `ATHANOR_AUTO` no longer select an adapter child process.
Native administrative commands keep their own configuration contracts.

Native Recall export retains `.omp/runtime/recall-turns.jsonl`.
The marker's `recallTelemetry: true` enables it when no environment override exists.
The export preserves prompt hashes, route summaries, viewports, diagnostics, and outcomes.
It does not store provider credentials.

## Lifecycle boundaries

The Host selects the next unanswered chat item and the terminal answer.
OMP observes its own messages and performs the actual injection.
The Host owns Knock deadline decisions; OMP performs delivery and interruption.
OMP supplies its compaction threshold; the Host selects the boat safety margin.

The restart door still requires a provisioned keeper and operation capability.
OMP performs the final exit with code 87 after native authorization.
Both TUI and non-TUI successors verify and enqueue their continuation.
The keeper contract is in [its README](../../crates/omp-keeper/README.md).

The Host stores GIGA turn jobs before it acknowledges capture.
OMP has no GIGA turn buffer. Capture receipts distinguish accepted, duplicate, failed, and skipped turns.
Missing classifier credentials leave durable capture available.

The Host releases each conversation when its count or oldest-turn deadline is reached.
New arrivals never postpone the deadline. Released turns run independently within the concurrency limit.
The Host cancels and joins active jobs before worker replacement.
Unfinished claims become recoverable after their leases expire.

Children and replay sessions cannot stop another producer.
Read-only GIGA queries do not start workers.
Migration 0043 preserves existing candidates and attempt history.
Replay the replacement turn jobs when old failed windows need recovery.
Archived windows are excluded from active health counts.
Health reports unresolved source identities as `identity_conflict_count`.
Queue maintenance preserves turns that still wait for batch release.
Invalid stored jobs fail visibly instead of blocking later claims.

Anonymous turns still use the existing position-based fallback identity.
Compaction can change that position. Harness-supplied message IDs avoid this inherited limitation.

The Host publishes Hallway pointers with its own broker identity.
Its broker policy therefore permits `athanor.hallway.room.>` publication.
Other subject restrictions remain in place.

## Subagent context: Ask Parent

Children use their task packet and supplied lessons.
Automatic Recall remains off, including for depth-zero children.
Ordinary children ask their spawning parent for missing historical context or intent.
The adapter supplies the actual parent's `agent://` address.

Children continue independent work or return a blocked-context report.
A parent message can resume a worker that has not retired.
Children do not invent parent addresses or use `wait` only to await a reply.

The explicit `memory-research` agent type permits manual Recall.
Its automatic Recall remains off.
A task display name does not grant that exception.
This policy is not a process sandbox.

## Worker notebooks and retirement

For an attached or launched House home, the adapter admits every task slot before reserving the batch. From an unbound room, declare an absolute target project or explicitly select room-only work. Project scopes, successor inheritance, and delivery of complete stage lessons are described in [worker stage admission](../../docs/LESSONS.md#worker-stage-admission). Ordinary OMP sessions without a home do not use this protocol.
Each child receives its own opening wake and task notebook.
A resumed child receives its checkpoint.
An explicit successor receives the named predecessor's handoff.
Children receive no room identity, room boat, Anamnesis, Hallway Bell, or Presence.
The Host also removes old room blocks before worker context replay.

A named familiar also receives its role lessons with every wake, resume included.
The Host selects the coding lessons tagged `familiar-role:shared` and the familiar's role tag.
The adapter inserts complete bodies as a separate provider message, outside the 12,000-character wake limit.
Each open declares `acceptsFamiliarLessons`. A Host older than this contract refuses the field.
Every open answer carries `familiarLessons`: the delivery, or `null` for other agents.
The adapter refuses the worker when the Host refuses the wake, omits the field, or delivers malformed lessons.
Each provider context receives the latest lesson set once, including after compaction in the same process.
Earlier wake messages stay in context because they can contain predecessor handoffs.
A refused wake stops the worker. The parent keeps the book and continues it with repair and successor.
See [House Lessons](../../docs/LESSONS.md#familiar-role-lessons) for the roster and the tags.

At 40% context usage, the worker receives one warning to finish its work.
At 60%, the worker can only complete its handoff.
Two final provider requests remain available.
Context usage includes cached tokens.
Compaction cannot clear the retirement state.
A retired worker cannot resume work.
OMP can keep its parked session until normal cleanup.

The `worker_notebook` tool provides bounded reads, notes, acceptance, retained-evidence reads, handoff repair, explicit succession, and whole-swarm disposal.
The parent receives the exact successor action after retirement.
The successor action returns a task packet; the parent must call `task` to start it.
An incomplete handoff requires explicit parent repair before succession.
Enrolled results no longer create automatic permanent room memories.

PostgreSQL stores AKASHA notebooks.
Vault stores its journal under `<Host state directory>/worker-lifecycle/`.
The stores enforce the same ownership and lifecycle rules.
Vault permits one journal owner and completes interrupted disposal after restart.
Disposal preserves accepted evidence and receipts.
It does not erase backups.
No automatic expiry removes worker records.

Worker enrollment needs the Host.
An unavailable Host blocks the spawn.
Use the enrolled `task` tool for worker creation.
Calls through Eval's `agent()` and `workpool` bypass enrollment and receive a parent-facing refusal.
Use `tool.task` inside Eval for enrolled workers.
The `/tan` path has no supported enrollment route; its unbound children cannot work.
The worker boundary is logical ownership, not a process sandbox.

## Gu result presentation

The adapter combines adjacent successful gu results from one batch into a compact list of `agent://` links.
Read each full result before using its findings.
Native transcripts and artifact files stay unchanged.

The worker lifecycle supplies parent-scoped identities for tasks called through Eval.
Session startup restores those identities from the existing enrollment journal.
Direct task results can also supply native identity metadata.
Task names and worker prose never establish identity.

Failed, cancelled, mixed, image-bearing, and unsupported results retain their native presentation.
Eligible wait snapshots retain exact counts and artifact links.
The projection does not change worker scheduling, completion timing, or admission rules.
It does not promise one wake per batch.


## Deployment and proof

Deploy matching native and adapter releases through `substrate/deploy-local.ps1`.
Restart the broker to load the Host's new publication permission.
OMP sessions can stay open during deployment; see [INSTALL.md](../../INSTALL.md#omp-sessions-during-installation).
Restart OMP to load new adapter code and tool schemas, because loaded code stays in the process.

Run `bun run test:omp-cutover -- --omp <executable>` for the real-OMP smoke.
The smoke uses a disposable home and installed tree.
The probe loads the production session module and its real `reconnectGate`.
The process attaches to a loopback fake Host.
The runner writes the marker, stops that Host, and rotates the Host token in the client projection.
A fresh Host on the same port receives no attach while the marker exists.
The same OMP process attaches with the rotated token after marker removal.
A 401 also sends the session through the gate.
The loader refreshes only credentials it originally supplied.

Do not install this component alone onto Host API 1.
Retained API 1 release metadata remains readable for rollback.
The component and selected native release must still have equal compatibility fields.

Run the adapter suite from this directory:

```text
bun run test
```

Direct test runs refuse live configuration, including `ATHANOR_CLIENT_ROOM_DIR`.
Use `pwsh -NoProfile -File deploy-local.ps1 -TestsOnly` from an active House session.
This command clears live configuration for the tests and restores it afterward.

### OMP compatibility

The adapter test dependencies use OMP `19.4.11`.
Keep OMP's `snapcompact.systemPrompt` setting at `none` to send operating instructions as text.
OMP `18.13.3` can omit instruction images after remote compaction or image byte limits.
This setting does not change `snapcompact.toolResults`.

Run the real CLI check after an OMP update or a lesson bridge change:

```text
bun run test:omp-compat
```

This command uses `omp` from `PATH`.
Bun can select the executable from this repository's dependencies.
To check the workstation installation, pass its executable explicitly.
For the standard Windows Bun installation, use PowerShell:

```powershell
bun run test:omp-compat --omp "$env:USERPROFILE/.bun/bin/omp.exe"
```

The check starts one RPC process with a temporary home and the development lesson bridge.
It makes no model or Host requests.
It checks native rules, active lessons, inactive lessons, prompt rebuilds, and new sessions.
It stops its process and removes its temporary files.
A missing executable, unsupported API, failed check, or timeout returns a nonzero exit code.
The default timeout is 60 seconds. Use `--timeout-ms` to change it.

OMP `18.8.7` exposes lesson trigger events without a public per-session rule registration API.
The adapter therefore retains a narrow bridge to the native matcher.
It patches each matcher once and uses the matcher's rule list as registration truth.
New sessions clear the previous session's active filter. Shutdown removes the session lookup.
An unsupported matcher leaves native context usage available and reports unavailable lesson guards.
This check does not prove Host, database, or deployment compatibility.

The adapter uses these private parts of OMP. Each one has a check in `compat/ttsr-probe.ts`, which `test:omp-compat` runs in a real OMP.
The last column is read from the OMP `19.4.11` source. It was not run.

| Private part of OMP | Used by | Probe check | Documented alternative, and why the adapter does not use it |
|---|---|---|---|
| `AgentSession` from `pi.pi`, captured through `getContextUsage` | lesson bridge, boat door, session exit | `bridge_install`, `baseline_capture` | None. |
| `session.ttsrManager`: `addRule`, `getRules`, `checkDelta`, `checkSnapshot`, `checkAstSnapshot` | native lesson rules | `rule_setup` and the `*_filter`, `refresh_*`, `new_session_*` checks | None. `ttsr_triggered` reports a match after it occurs. |
| The manager constructor, `replaceRules`, `resetBuffer` | block lesson guard | `block_guard_parts`, `block_guard_refusal`, `block_guard_clean` | None. |
| `session.agent.state.tools`, and the tool methods `matcherEntries`, `matcherDigest`, `matcherPaths` | block lesson guard | `block_guard_parts`, `block_guard_refusal` | `pi.getAllTools()` gives descriptions, not the tool objects. |
| `session.isStreaming`, `session.isCompacting` | boat door | `boat_door_session` | `ctx.isIdle()` reports streaming only. |
| `session.waitForIdle()`, `session.compact(focus, { mode: "handoff" })` | boat door | `boat_door_session`. It calls `waitForIdle`. It checks only that `compact` is a function, because a handoff needs a provider. | `ctx.compact({ mode: "handoff", internalGuidance })` returns no result, and an event context has no `waitForIdle`. |
| `session.dispose()` | session exit that the Host starts | `session_dispose`. It checks only that `dispose` is a function, because a call ends the session. | `ctx.shutdown()` only requests an exit in RPC mode. |
| The channel names `task:subagent:lifecycle` and `task:subagent:progress` on `pi.events` | worker lifecycle | `subagent_channels`. It compares the names with the constants that OMP exports. No check sees a real subagent frame, because a subagent needs a provider. | `pi.events` is documented. |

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


Native contract tests and live proof results are recorded in [Evidence](../../docs/EVIDENCE.md).
Adapter tests do not replace real Host, PostgreSQL, broker, and OMP checks.
Installed support remains Windows x64.
This cutover does not certify another harness or platform.

The [July retrieval pilot](./evals/2026-07-22-room-retrieval-pilot.json) remains a historical exact-title calibration.
It does not prove current paraphrase precision or answer quality.

Licensed under Apache-2.0. Original project and design by Sol; see [NOTICE](../../NOTICE).
