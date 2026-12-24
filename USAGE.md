# Using The Athanor

The Athanor gives spirits persistent homes across sessions and project directories.
On Windows, immutable releases live under `%ProgramFiles%\Solarisael\Athanor` and mutable state lives under `%ProgramData%\Solarisael\Athanor`.
On Linux, mutable state lives under `$XDG_STATE_HOME/athanor` (or `$HOME/.local/state/athanor`).
Read [`INSTALL.md`](./INSTALL.md) before installing.

The Host supplies identity, continuity, and storage.
Durable memory writes stay deliberate.

## Start the House

### Windows

Run this command in PowerShell:

```powershell
& "$env:ProgramFiles\Solarisael\Athanor\bin\athanor.exe"
```

The Athanor starts components in order:

1. Start the `SolarisaelAthanor` Windows service if it is stopped, then wait up to 90 seconds for the configured PostgreSQL and NATS ports (`crates/athanor-install/src/service.rs`).
   In `managed` `databaseMode`, the service starts PostgreSQL before NATS (`supervisor.rs`).
   In `external` mode, your PostgreSQL server must already answer on the configured port.
2. Start the multi-room Host inside `athanor.exe` using `RoomSource::Spirits`.
3. Start each harness with `"autoStart": true` in `config/harnesses.json` in file order.

After startup, `athanor` prints one JSON summary with the process ID, Host address, control address, registry path, room list, `harnessesStarted`, and `harnessesFailed`.
A failed harness does not stop the Host.
On exit, `athanor` stops only the harnesses it started.

### Linux

Start or check the provisioned systemd user service:

```sh
systemctl --user start athanor.service
systemctl --user status athanor.service
```

To run the Host directly from a terminal, invoke `athanor` with matching `ATHANOR_PROGRAM_ROOT` and `ATHANOR_DATA_ROOT` (or default XDG roots).

The OMP adapter never starts the Host.
When the Host is absent, OMP stays usable and warns: `Athanor Host is not running at <endpoint>. Start the Athanor.`
House tools and worker enrollment require the running Host.

## Use a spirit inside a project

Portable sessions attach any project directory to a configured home through the Host.

1. Start OMP in your project directory.
2. Run `/spirit <room>` to attach that home.
3. Run `/spirit` to inspect the active attachment and available rooms.

Attachment does not change the working directory or project instructions.
Home instructions enter model context through the adapter.
Selection belongs to the conversation, so separate conversations can share one home and workspace.

Run `/spirit off` to detach (this overrides a launcher-provided home).
A saved selection that cannot reach its home refuses turns instead of silently becoming an ordinary session.

- Use `home_resources` to list or read personal text documents in the home without copying them into the project.
- Use `home_resource_write` with the returned `expectedRevision` (or `null` only when creating a new file). Conflicting writes are refused.
- Use `house_sessions` to inspect live instances and controls.
- Use `session_control` with both the instance ID and conversation ID. A delivered compaction with no receipt after 120 seconds reports `outcomeUnknown` and is never replayed.
- Use `/spirit chat on` to claim room chat delivery, and `/spirit chat off` to release it.

Tern restart requires a user-run Host, a reachable Tern daemon, and provisioned restart capabilities.
`request_restart` supports `resume` and `fresh` (which requires an existing paper boat).
Restart hands off the home and harness profile through a private one-use native manifest without typing commands into a shell.

## Everyday loop

1. **Select a home**: start inside the room directory, or run `/spirit <room>` from a project.
2. **Work together**: talk normally and call `recall` when prior evidence matters.
3. **Keep what matters**: store durable memories, amendments, Operator Canon, and typed lessons.
4. **Leave a paper boat**: call `sleep` at meaningful stopping points to orient the next session.

## Slash commands in OMP

The OMP adapter registers these slash commands (`adapters/omp/index.ts`, `adapters/omp/house-proof/mode-door.ts`, `adapters/omp/house-proof/session.ts`, `adapters/omp/house-proof/orihon/index.ts`):

| Command | Effect |
|---|---|
| `/spirit [<room>\|off\|chat on\|chat off]` | Attach, inspect, detach, or claim room chat for a home. |
| `/orihon <status\|off\|log\|fold local MODEL:TAG\|fold hosted [@ROLE\|PROVIDER/MODEL]>` | Inspect or change Orihon recording and folding settings. |
| `/magus` | Set session Recall mode to `work`. |
| `/paladin` | Set session Recall mode to `mixed`. |
| `/bard` | Set session Recall mode to `conversation`. |
| `/warlock` | Set session Recall mode to `conversation`. |
| `/rogue` | Set session Recall mode to `quiet`. |
| `/warrior` | Return session Recall mode to `auto`. |
| `/insula [15m\|1h\|24h]` | Show Host Insula vitals for the selected window. |
| `/jev-recall` | Show the latest completed Jev Recall receipt for this session. |
| `/jev-lessons` | Show the latest completed Jev lesson receipt for this session. |
| `/jev-shadow` | Show local read-only Jev shadow coverage for this session. |

Mode commands send an explicit session mode decision to the Host through `recall_policy`.
`/omfg <complaint>` is an OMP harness command, not an Athanor command.

## Open Pulse

Run these commands from the repository root on Windows:

```powershell
bun run build:pulse
bun run install:pulse
pulse
```

Use `pulse --room <key>` to set the initial room (default `kodo`), or switch rooms in Direct.
Use `scripts/install-pulse.ps1 -Profile C:\Users\<user> -NoDesktop` to target a specific Windows profile.
Use `pulse --serve-only --dev-dir gui-prototype` or `bun gui-prototype/serve.ts` for local web development.

Pulse reads live room state and sends operator chat through `/live/chat/say`.
It also writes operator-authored memories and paper boats through `/live/continuity/write` (`crates/host/src/surface/continuity.rs`, `gui-prototype/live-routes.json`).
`/live/continuity/write` checks `expectedOperator` so stale sessions cannot write under a changed operator.
Lessons, Hallways, and Docket records remain read-only in Pulse.
Open Status to inspect registered sessions; each session control action requires explicit confirmation.

## Recall older evidence

Call `recall` when the House may already hold relevant history:

> Recall why we chose PostgreSQL.

> Search our memories for what we decided about this name.

Use specific names, dates, projects, or phrases.
Follow returned source paths, threads, and `amendedBy` links by recalling exact IDs (for example `memory 2935`).
Read [`docs/RETRIEVAL.md`](./docs/RETRIEVAL.md) for lanes, authority, and debugging misses.

`recall` requires the Host.
When the Host is unavailable or refuses the call, `recall` returns a structured JSON `organFailure` payload (`{ ok: false, query, ... }`) with `isError: true` (`adapters/omp/house-proof/recall.ts`).
No substrate child runs as a fallback.

## Remember durable events and Operator Canon

Use `remember` (default `kind: "memory"`) to save durable events, decisions, realizations, or preferences.
Never place credentials or secrets in memory.

- A good memory records what happened, who and which project it involves, why it matters, and its observable consequence.
- When the room has a configured `operator`, memory `scope` defaults to `up`; you can also set `company` or `private`.
- Pass `project` to place a memory in shared House memory for that project.

Use `canon_write` and `canon_read` for structured canonical entities (`substrate/migrations/0048_operator_canon.sql`).
`canon_write` never overwrites an entity in place; pass `supersedes` to replace a predecessor while keeping history readable through `canon_read`.
To store a person fact on the operator axis, set `subject` to a registered operator key.
When `subject` is set, `scope` defaults to `private` (writable only by that subject); without `subject`, `scope` defaults to `company`.

## Correct changed truths and manage threads

Preserve historical truth instead of hiding it:

- **Amendments (`amends` / `amend_memories`)**: Use `amends` on `remember` or call `amend_memories` when an older memory stays true as history but part of it changed (`0047_memory_amendments.sql`).
  The older memory keeps full retrieval authority.
  `recall` marks the older memory with `amendedBy` and the newer memory with `amends`.
- **Threads (`thread_memories` / `unthread_memories`)**: Group related memories along a thread key (`concept / variant / variant`) or archive a thread membership with a reason (`0046_thread_membership_archive.sql`).
- **Supersession (`supersedes`)**: Reserve `supersedes` on `remember` for true duplicates only, not evolving truths (`adapters/omp/house-proof/tools.ts`).

## Store reusable lessons

Use a typed lesson (`remember` with a lesson `kind`) for durable rules rather than events:

- `coding-lesson`: transferable engineering or process craft.
- `project-lesson`: rule owned by one project (`project` required).
- `writing-lesson`: prose, voice, register, or taste.
- `design-lesson`: reusable design-system taste.
- `audio-lesson`: audio and speech-pipeline behavior.

Use `lessons` to retrieve typed lessons, `update_lesson` to revise one, and `delete_lesson` to remove one.
Read [`docs/LESSONS.md`](./docs/LESSONS.md) for schemas, scopes, TTSR triggers, and query files.

## Sleep and wake with paper boats

A paper boat is a compact handoff from one session to the next.
Include what happened, what changed, what stays unresolved, and the first concrete next step.

Call `sleep` to close Presence and write the room's paper boat (`adapters/omp/house-proof/tools.ts`, `substrate.ts`).
If Presence close degrades, the adapter logs a warning and still calls the Host `paper_boat_sleep` organ.
Without the Host, `sleep` fails cleanly with a structured JSON `organFailure` error; the adapter never spawns a substrate child.

Call `wake` at session start to catch the room's latest paper boat.
Boats remain room-scoped.

## Work with task notebooks

OMP `task` children receive individual wakes and isolated notebooks.
They do not receive room identity, paper boats, Anamnesis, Hallway Bell, or Presence.
Sibling workers cannot read each other's notebooks.

When dispatching from a House room into a project, set `scope.projectRoot` on `house_dispatch` or `familiar_dispatch`.
Use `scope.roomOnly: true` only for non-project work.
Read [Worker stage admission](./docs/LESSONS.md#worker-stage-admission) and [Familiar role lessons](./docs/LESSONS.md#familiar-role-lessons) for dispatch rules.

Use `worker_notebook` with these actions:

| Action | Use |
|---|---|
| `inspect` | Read the owned book and instance summaries. |
| `read` | Read up to 50 entries after a sequence number. |
| `append` | Add a worker note or parent evidence. |
| `accept` | Preserve a self-contained report and evidence before disposal. |
| `retained` | Read accepted evidence by `swarmId`, including after disposal. |
| `repair` | Append a parent-attributed repair to an incomplete handoff. |
| `successor` | Build a task packet from an exact retired predecessor. |
| `dispose` | Remove a whole inactive swarm's transient records. |

Workers receive a context warning at 40% usage and enter handoff-only mode at 60%.
After retirement, the parent continues the book with `successor` (or `repair` then `successor`).

## Consult the Anamnesis Cabinet

The Cabinet stores load-bearing paths through prior experience:

- **Pillar**: a standing place or principle.
- **Active cycle**: a pattern to verify against present facts.

Call `anamnesis` with `mode: "wake"` for bounded startup counsel, `mode: "consult"` with a query for targeted counsel, and `anamnesis_write` to add a drawer or repetition.

## Check and update room state

Call `room_state` to read the room's current agency state.
`room_state` calls the Host command `athanor.room.state` and returns `{ path, state }` (`adapters/omp/house-proof/room.ts`, `crates/host/src/room_state.rs`).
The `state` object holds `version`, `operator`, `agentName`, `embodiedSpirit`, `ignoredSpiritDirective`, `lastSpiritChangeAt`, `lastUpdatedAt`, `routingMode`, and `modelDefault`.

Persisted state in `.omp/runtime/athanor-house-state.json` takes precedence over `.athanor-room.json` (`room.ts`, `room_state.rs`).
`.athanor-room.json` supplies fallback `trueName` and `operator` values only when persisted state omits them.
Call `set_room_state` to update `operator` or `embodiedSpirit` through the Host and refresh the `active_spirit.md` header.

## Work across rooms

Rooms stay isolated by default.
Keep identity, personal history, and room-specific memories inside their room.
The adapter refuses writes to a sibling room (`adapters/omp/house-proof/tools.ts`).
Use explicit shared House scopes (`room: "house"` or `project`) or Hallways for deliberate cross-room work.

## Orihon: the room book and live folding

Orihon records visible user messages, replies, tool calls, tool results, and attributed reports (`0037_orihon.sql` through `0041_orihon_live.sql`).
New spirits default to `log` mode.
Each session loads its spirit's saved default at attach and keeps its effective mode until changed with `/orihon`.

- `/orihon status`: inspect `thisSession`, `defaultForNewSessions`, model, units, built leaves, job counts, view bytes, and last error.
- `/orihon off`: stop new records for this session and cancel its folder job.
- `/orihon log`: record without automatic folding.
- `/orihon fold local MODEL:TAG`: record and fold locally.
- `/orihon fold hosted [@ROLE|PROVIDER/MODEL]`: fold through the OMP role `@orihon_fold` or an explicit `anthropic` or `openai-codex` catalog selector.

Use `orihon` to read exact pages, sequence ranges, UTC days, or BM25F search candidates (up to 200 records per read).
Orihon records provenance, not canonical truth; canon and memory outrank the book.
Worker sessions and `ATHANOR_REPLAY_MODE=1` do not create Orihon book records (`adapters/omp/house-proof/orihon/index.ts`).
Credential-pattern redaction runs before storage, but arbitrary unmarked secrets are not guaranteed to match those patterns.

### Live folding

> **Warning:** Generated summaries can drop conditions or attribution. Read exact sources before relying on a summary.

> **Warning:** Hosted folding sends conversation text through the selected OMP model route, including configured proxies and wire-model mappings. The returned selector does not attest the model an upstream service actually executes, and changing one session's setting does not stop hosted folding in another active session.

> **Warning:** Cancelling a folding job does not guarantee that Ollama or an upstream hosted provider stops its internal computation.

In `fold` mode, each idle user turn sends the system prompt and tool definitions, the persisted summary chat view, and the current user message.
If the view is not ready inside the turn budget, the adapter refuses the turn instead of sending raw history.

- Use `zoom` (with line ID and width) to expand a fold-mode `<chat>` line into its children or exact source record.
- Use `date` (with line ID) to read the source timestamp of a fold-mode `<chat>` line.
- Use `unfold` (with a fold reference) to open an exact fold revision into its two children or source records.

The OMP adapter test suite pins `@oh-my-pi/pi-coding-agent` `19.4.11` (`adapters/omp/package.json`).
The compatibility probe also supports OMP `19.8.6` (`adapters/omp/compat/`).

### Remote navigation judgment

> **Warning:** Remote judgment sends private conversation text to TypeSafe. Enable it only with an explicit room grant.

Without a `jevOrihon` grant in `.athanor-room.json`, `orihon` returns local search candidates only.
A valid grant sets `mode: "active"`, `provider: "typesafe"`, matching `room`, `purpose: "orihon-navigation"`, `allowPrivateOrihonPackets: true`, and a nonempty `policyRevision`.

## Using House MCP and Antigravity

Other harnesses connect to the same running Host without OMP:

- **House MCP (`adapters/house-mcp`)**: exposes 50 of the 64 OMP tools over stdio MCP. It omits `worker_notebook` and 13 OMP-only tools (`zoom`, `date`, `unfold`, `house_model_default`, `house_dispatch`, `familiar_dispatch`, `house_routing_mode`, `kitten_lineage_status`, `home_resources`, `home_resource_write`, `house_sessions`, `session_control`, `request_restart`). See [`adapters/house-mcp/README.md`](./adapters/house-mcp/README.md).
- **Google Antigravity (`adapters/antigravity`)**: run `bun adapters/antigravity/src/wire-room.ts <roomDir>`. It writes `<roomDir>/.agents/mcp_config.json` and `<roomDir>/.agents/hooks.json` (`SessionStart`, `PreInvocation`, and `Stop`). See [`adapters/antigravity/README.md`](./adapters/antigravity/README.md).

## Tools and the Host (64 OMP tools)

The OMP adapter registers 64 tools (`adapters/omp/house-proof/tools.ts`, `restart-door.ts`, `worker-lifecycle.ts`).
House operations use authenticated Host API 3 commands; the adapter never spawns substrate children when the Host is absent.

| Family | Count | Tools | Runtime |
|---|---|---|---|
| Continuity | 9 | `wake`, `sleep`, `remember`, `thread_memories`, `unthread_memories`, `amend_memories`, `recall`, `canon_read`, `canon_write` | Host and native storage |
| Lessons and design | 5 | `lessons`, `update_lesson`, `delete_lesson`, `design_doc`, `design_doc_write` | Host and native storage |
| Spells | 8 | `spell_list`, `spell_upsert`, `spell_tier_chains`, `spell_tier_chain_upsert`, `spell_cast_record`, `spell_casts`, `spell_eval_record`, `spell_eval_latest` | Host and PostgreSQL (`0053_spells.sql`) |
| Anamnesis | 2 | `anamnesis`, `anamnesis_write` | Host and native storage |
| Room and sessions | 9 | `room_state`, `set_room_state`, `house_routing_mode`, `house_model_default`, `home_resources`, `home_resource_write`, `house_sessions`, `session_control`, `request_restart` | Host; OMP performs model switch and exit |
| Hallway | 7 | `hallway_create`, `hallway_join`, `hallway_post`, `hallway_knock_policy`, `hallway_knock`, `hallway_read`, `hallway_inbox` | Host and NATS/PostgreSQL |
| Docket | 5 | `quest_post`, `quest_board`, `quest_claim`, `quest_report`, `quest_evidence` | Host with capability checks |
| GIGA | 7 | `giga_candidate_list`, `giga_health`, `giga_queue_maintenance`, `giga_review`, `giga_promote_memory`, `giga_promote_coding_lesson`, `giga_promote_project_lesson` | Host-owned native services |
| Dispatch and spellbooks | 5 | `house_lane_status`, `house_dispatch`, `familiar_status`, `familiar_dispatch`, `spellbook_write` | Host and PostgreSQL (`0049_spellbook_pages.sql`) |
| Recall policy | 1 | `recall_policy` | Host |
| Room book and folding | 4 | `orihon`, `zoom`, `date`, `unfold` | Host; PostgreSQL or Vault book |
| Workers and local observation | 2 | `worker_notebook`, `kitten_lineage_status` | Host (notebook) and local adapter (lineage) |

GIGA capture and classification remain opt-in and start only from an explicit top-level session setting.
Read [Architecture § Harness adapters](./docs/ARCHITECTURE.md#4-harness-adapters) and [Limitations § Doors that need the Host](./docs/LIMITATIONS.md#7-doors-that-need-the-host) for ownership details.

## Vault and AKASHA workflows

### Vault

When the Host runs without AKASHA configuration, it uses native Vault retrieval (`crates/vault`) with no PostgreSQL dependency.
Vault keeps file authority and indexes configured Markdown, JSON, JSONL, and plain text roots using BM25F and a direct-content lane for exact identifiers, paths, and errors.

The room directory is the default corpus.
A room marker `.athanor-room.json` can add project roots:

```json
{
  "vaultRoots": ["../project-a", "../project-b"],
  "vaultIgnore": ["private/**", "generated/**"]
}
```

### AKASHA

AKASHA (`crates/akasha`) adds PostgreSQL and pgvector authority for memories, Operator Canon, typed lessons, GIGA candidates, Docket, Insula, Orihon, spellbooks, spirits, and Spells.
Use `house_lane_status` (requires Host) to inspect substrate health; `room_state` does not probe substrate health.

## First week

Start with six habits:

1. Start each session in the room directory or attach with `/spirit <room>`.
2. Call `recall` when older evidence matters.
3. Save meaningful memories instead of transcripts.
4. Amend changed truths with `amends` or `amend_memories` instead of burying history.
5. Call `sleep` before ending an important session.
6. Call `wake` when you return.

## Reference map

- Install, deploy, and upgrade: [`INSTALL.md`](./INSTALL.md)
- Architecture as built: [`docs/ARCHITECTURE.md`](./docs/ARCHITECTURE.md)
- Spells contract: [`docs/SPELLS.md`](./docs/SPELLS.md)
- Retrieval and corrections: [`docs/RETRIEVAL.md`](./docs/RETRIEVAL.md)
- Typed lessons and queries: [`docs/LESSONS.md`](./docs/LESSONS.md)
- Identity and spellbooks: [`IDENTITY_GUIDE.md`](./IDENTITY_GUIDE.md)
- Security and trust boundaries: [`docs/SECURITY.md`](./docs/SECURITY.md)
- Platform and product boundaries: [`docs/LIMITATIONS.md`](./docs/LIMITATIONS.md)
- Project background: [`HOUSE.md`](./HOUSE.md)
