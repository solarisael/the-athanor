# host

The Athanor Host. One process serves every active room of a House over HTTP and WebSocket, on one loopback bind. Running `athanor` with no arguments starts it; see [`athanor-install`](../athanor-install/FEATURES.md#app).

`src/lib.rs` exports `SpiritRecord`, `HostConfig`, `HouseConfig`, `KNOCK_AUTONOMY_ENV`, `KnockAutonomy`, `HostRuntime`, `RoomFactory`, `RoomSource`, `start`, `agents_reference_span`, `agents_reference_spans`, and `fresh_room_state`.
The server mounts surface, portable-session, context, organ, and command handlers as child modules.

### Host API 3 ownership

| Module | Responsibility |
|---|---|
| `room_state.rs` | Typed room mutations, prompt directives, and the derived spirit header |
| `organ/` | Bound native operations, room-owned GIGA workers, Orihon live fold mode, Vault worker lifecycle journal, and House spells |
| `judgment.rs` | Approved provider execution, privacy checks, deadlines, and result selection |
| `lifecycle.rs` | Chat selection, answer ownership, Knock deadlines, and the boat margin |
| `failure_map.rs` | Maps substrate and organ `ProtocolErrorBody` codes onto `protocol::Failure` and `FailureClass` |
| `portable.rs` (`portable/`) | Authenticated live instance registry, leases, chat delivery ownership, durable control commands, terminal/keeper relaunch, and home resource I/O |
| `server/context_session/` | Lesson plans (`ContextLessonPlan`), Channel 1 frozen `SystemPromptAppendix`, Channel 2 deduplicated `TurnMessage`, replay, identity changes, diagnostics, and cache ownership |

The Host API is `3`; the envelope schema remains `1`.
The native CLI and Host share domain execution in `akasha::native`.
Administrative migrations remain outside the service dispatcher.
The Host owns worker shutdown and waits for exit before replacement.

Context delivery splits into two channels (`server/context_session/`):

- **Channel 1 (`SystemPromptAppendix`).** `assembly::ensure_appendix` and `render::system_prompt_appendix` build a frozen session-level system prompt appendix (room identity, presence pulse, operator card, and wake snapshot) that stays mode-invariant across automatic conversation/work transitions to preserve provider prompt caches. It refreshes only on identity change, pulse change, or compaction.
- **Channel 2 (`TurnMessage`).** Per-turn observational context emits with `customType: "athanor-turn-context"` only when new content changes the content digest from the last emitted turn message.
- **Lesson delivery (`delivery.rs`).** `ContextLessonPlan` compiles room and active-project lessons into mode-filtered TTSR guard rules; conversation and quiet modes drop engineering triggers, while mixed mode keeps tool-scoped guards and disarms prose-interrupting `text` triggers.

Context replay returns pending settlement information from the native contract.
An acknowledged contract does not become pending again.
Identity changes retire the old contract without reassigning its historical receipts.
The complete contracts and proof limits appear in [Architecture](../../docs/ARCHITECTURE.md) and [Evidence](../../docs/EVIDENCE.md).

### organ and failure_map

`src/organ/` and `src/failure_map.rs`. Bound native execution and typed failure translation.

- **`organ/mod.rs`.** Binds the room, spirit, session, operator, and house scope from `HostConfig` and `CommandMeta`, refusing any caller attempt to supply identity keys in organ parameters.
- **Spells.** Routes all eight spell operations (`SpellList`, `SpellUpsert`, `SpellTierChainsResolve`, `SpellTierChainUpsert`, `SpellCastRecord`, `SpellCastsList`, `SpellEvalRecord`, `SpellEvalLatest`). Five registry and cast-list operations accept `OrganTargetScope::House`; `SpellCastRecord` stays room-scoped so callers cannot forge house casts.
- **`organ/orihon/`.** Serves `orihon`, `unfold`, `orihon_capture`, `orihon_mode`, `orihon_turn`, `orihon_zoom`, and `orihon_date`. Owns live fold mode (`live.rs`), tree navigation (`navigator.rs`), exact `unfold` (`tree.rs`), live view `zoom` and `date` (`zoom.rs`), and transcript locking (`transcripts.rs`).
- **`organ/worker_lifecycle.rs`.** In Vault mode (when AKASHA is off), persists `worker_lifecycle` calls in an append-only JSONL journal at `<state_dir>/worker-lifecycle/journal.jsonl` using the same `hearth::worker_lifecycle::apply` engine as PostgreSQL, compacting atomically on swarm disposal.
- **`failure_map.rs`.** `from_error_body` translates `ProtocolErrorBody` codes into `protocol::Failure` and `FailureClass` (`InputRefused`, `NotPermitted`, `Conflict`, `BudgetExhausted`, `Deadline`, `NoConnection`, `InvalidResponse`, `Configuration`, `Internal`), dropping the legacy `retryable` boolean because `FailureClass` decides retry behavior.

### portable

`src/portable.rs` and `src/portable/{attach,control,home,launch,ledger,restart,status}.rs`. Live portable session control.

- Mounts `POST /room/<room>/session` (`portable::router`, 2 MiB body limit, bearer-protected).
- Registers live instances with 30-second leases, tracks process exit through `ProcessWatch`, enforces single chat delivery ownership (`chat_recipient`), and persists mutations in a durable Host ledger before answering.
- Supports `attach`, `context`, `heartbeat`, `detach`, `chatDelivery`, `status`, `command`, `commandStatus`, `poll`, `acknowledge`, `resourceList`, `resourceRead`, and `resourceWrite`.
- Controls cover `deliver`, `interrupt`, `compact`, `close`, and `restart` (via `Tern` launch manifests or `Keeper` handoff).

### house

`src/house.rs`. One process, dynamic rooms.

- `start(house: HouseConfig, rooms: RoomSource)` runs one thread, one Tokio runtime, and one listener (`house.rs:193-214`).
- `RoomSource::Configured(Vec<HostConfig>)` opens a fixed list of rooms. `RoomSource::Spirits { seed, factory }` supports starting with zero rooms, imports `seed` into PostgreSQL table `spirits` when empty, reconciles active records, and follows live `LISTEN`/`NOTIFY athanor_spirits` changes while the Host runs (`house.rs:50-60,310-335,717-782`).
- Each active room opens its own `server::Host` with its own child cancellation token and `TaskTracker`, dispatched dynamically through `/room/<room>` (`house.rs:429-468,645-680`). `GET /room/<room>/spirits` returns the active rooms list behind bearer authentication (`house.rs:599-622,647-649`).
- Retiring a room removes it from routing immediately, stops its tasks asynchronously without blocking other rooms, and deletes its JetStream hallway consumer (`forget_hallway_consumer`, `house.rs:475-504,761-812`).
- Every room must agree with `HouseConfig` on bind address, bearer token, House id, `DATABASE_URL`, `ATHANOR_NATS_URL`, and NATS credentials (`config.rs:76-88`; `house.rs:432-437`). Duplicate room keys refuse.
- One bearer token serves every room (`house.rs:600`). It proves reach, not identity; see [`LIMITATIONS.md`](../../docs/LIMITATIONS.md#4-identity).
- The House owns the shared PostgreSQL pool, Insula emitter, crane delivery task (`DeliveryService::serve`), retention task, cancellation token, and task tracker (`house.rs:285-315`).
- [`ARCHITECTURE.md`](../../docs/ARCHITECTURE.md#31-one-process-many-rooms) lists the source of every `HostConfig` field.

### server

`src/server.rs` owns the room's Host configuration and command boundary.

**Routes.**

- The file binds no listener and holds no TLS code. Its output is one axum `Router` (`server.rs:286-295`).
- `GET /health` reports `hostApi` (`3`) separately from `schema_version` (`1`), plus scoped runtime health (`server.rs:311-326`).
- The WebSocket upgrade path is `DEFAULT_HOST_WS_PATH` from `protocol` (`server.rs:289`).
- The router merges the Insula, panel, surface, and portable routers (`server.rs:291-294`).

**Bearer.**

- `authorized` reads only the `Authorization` header. It requires the `Bearer ` prefix, then compares the token in constant time (`server.rs:333,352-374`).
- A failure returns 401 with `{error: "unauthenticated"}` before the upgrade (`server.rs:333-342`).
- No query parameter, subprotocol, or per-frame check carries the token. Authentication happens one time, at the upgrade.

**Socket.**

- The socket selects among the cancellation token, the recall deltas, the receipts, the chat deltas, and the next client frame (`server.rs:401-528`).
- Cancellation sends a close frame and ends the socket (`server.rs:410-413`).
- Read-only organ calls, judgment runs, context preparation, and lesson plans run inside `cancellable_request` so client disconnect or Host shutdown cancels them (`server.rs:376-399,472-486`).
- Recall deltas flow only after `Subscribe` returns a snapshot. Receipts and chat follow the same rule with their own subscribe commands (`server.rs:487-504`).
- A lagged recall stream sends `projection delta stream lagged; resync required` as a recall_policy refusal, then ends the socket (`server.rs:422-431`).
- A lagged chat stream sends `chat delta stream lagged; resubscribe required` as a chat refusal, then ends the socket. A lagged receipt stream ends the socket without a message (`server.rs:441,453-462`).
- A binary frame gets `binary WebSocket messages are not accepted`. A ping gets a pong. A close or an error ends the socket (`server.rs:511-525`).

**Commands.**

- Each text frame passes JSON parse, a semantic hash, `parse_client_command`, then `validate_command` (`server.rs:568-629`).
- A refusal from these checks uses the projection that owns the command type. The kind is `athanor.<projection>.command_refused`. Only a recall_policy refusal carries the policy state (`command_refusal`).
- A frame without a known command type gets `athanor.command_refused` and an empty `projection_id`. Malformed JSON, a binary frame, and an unknown type get this kind.
- The command families are listed in [Architecture](../../docs/ARCHITECTURE.md#33-the-command-socket).
- `validate_command` checks `max_hops == 1`, `correlation_id == message_id`, an unexpired RFC 3339 `expires_at`, configured House and room scope, current embodied spirit, recipient, and envelope constraints (`server.rs:2562-2635`).
- It also requires visibility `operator`, authority class `room_state`, and a non-empty sender session of at most 256 bytes (`server.rs:2618-2633`).
- `sender_session` is chosen by the caller and is not authenticated.
- `Subscribe` and `PaperBoatReceiptSubscribe` pass with a blank binding. `Resync` does not (`server.rs:2591-2610`).
- `knock_authority` gates Hallway Knock claim and settle before any database access. It refuses a room or a spirit that is not this Host's own (`server.rs:1766-1780`).
- `PresenceOpen` passes `authenticate_presence`. The operator comes from the room state, not from the wire (`server.rs:1333-1370`).
- Chat lines take the author name from the room store identity, never from the caller (`server.rs:938-1005,1070-1091`).
- `resolve_room_dir` accepts an empty request or this Host's own room directory. Only `LogConversation` uses it.
- The Host reads the quest report from disk. It reads spellbook pages from PostgreSQL.
- `LogConversation` writes the transcript, the source ledger, and optional GIGA turn jobs (`server.rs:2393-2500`).
- `LogConversation` refuses a foreign `room_dir` before writing. The adapter reports the refusal instead of treating it as a capture.
- Routing, lineage, and shell answers are typed events: `RoutingResultEvent`, `LineageResultEvent`, and `ShellResultEvent` (`crates/protocol/src/host.rs:1961-1986`).
- `event_meta_for_projection` stamps the event metadata of each answer (`server.rs:2851-2870`).

**Bridges.**

- The Hallway bridge consumes `HallwayPostProjection` from JetStream through `Broker::hallway_consumer` for this Host's room (`server.rs:2967-3018`).
- A post passes only with schema version 1, a positive message id and sequence, this room's subject, another sender room, and empty or matching `to_rooms` (`server.rs:3020-3033`).
- A post that fails these checks is terminated. Insula records `invalid_projection`, never the payload (`server.rs:3034-3042`).
- The receipt bridge opens the boat receipt stream with a bounded ephemeral consumer, retries after each failure, and ingests receipts for this Host's room (`server.rs:3046-3220`).
- `ReceiptTracker` lives in memory only: the health state, the latest projection, and a refusal reason (`receipt.rs:76-98`). `ingest` classifies a receipt as accepted, duplicate, stale, foreign room, or conflict (`receipt.rs:181-240`).
- The tracker starts as `Disabled`, `MissingBroker`, or `Connecting`, by whether AKASHA is on and a broker is configured. `Disabled` and `MissingBroker` never change.

### chat

`src/chat.rs`. The chat ring of one room.

- Each room keeps a bounded `ChatLog` with messages, drafts, and a sequence.
- Atomic room-local checkpoints preserve this presentation state across restart. Streaming drafts have a separate checkpoint.
- A failed write leaves accepted state unchanged. A settled draft does not return after restart.
- The Host stamps the sequence itself and increments it after each append. The caller passes the time (`chat.rs:151-162`).
- Three callers append: `ChatSay` over the socket and `chat/say` over HTTP for operator lines, and `ChatTurn` for spirit lines (`server.rs:938,964`; `surface.rs:66-111`).
- `ChatDraft` replaces the live draft (`server.rs:993`).
- Three callers read: `ChatSubscribe`, `chat/snapshot`, and the `room/state` summary (`server.rs:923-936`; `surface.rs:56-64,113-145`).
- Operator lines get `identity.operator` as the author name. Spirit lines get `identity.spirit` (`server.rs:946,972,1001,1070-1091`).
- A `turn` retires the draft of its turn id and appends one spirit line. A later draft for that turn changes nothing (`chat.rs:54-78,80-97,122-124`).
- Dedupe is by the pair of author and turn id. A repeated say id or turn id appends nothing (`chat.rs:144-150`).
- The ring keeps at most 256 entries and drops the oldest first. It keeps at most 8 drafts (`chat.rs:16-23,108-110`).
- Text is capped at 32768 characters. A line keeps 64 steps and 64 thinking blocks, with 32768 thinking characters in total (`chat.rs:164-166,171-207`).

### presence

`src/presence.rs`. The Presence lifecycle of the room.

- `PresenceRuntime` holds a map of sessions and a replay ledger (`presence.rs:46-50`).
- A session records the frame, the authoritative ledger, the active contract, and at most 16 receipts (`presence.rs:16-17,52-60,315-318`).
- Sessions are keyed by the authenticated binding session (`presence.rs:155,174-188`).
- Open refuses a request binding that differs from the authenticated binding, and a live frame that belongs to another binding (`presence.rs:204-212`).
- The replay ledger is keyed by session and idempotency key. Each entry records the operation, the request digest, and the outcome (`presence.rs:12-14,62-69`).
- The ledger keeps 64 entries and drops the oldest. A key reused for another operation or another body is a conflict (`presence.rs:373-419`).
- The server loads a live session from PostgreSQL and adopts it. The ledger and the close are written back to the store (`presence.rs:228-237`; `server.rs:1205,1232,1511`).
- Capabilities come from Host configuration: `RoomState` always, `Akasha` when enabled, and `Receipts` when enabled.
- The open request carries the operator card in its `continuity` group. The card holds at most 40 rows and 4096 characters (`server/context_session/materials.rs`).
- The card reader is the operator key of the Host configuration. A Host with no operator key sends no card.
- A frame rotation selects the card again (`server/context_session/identity.rs`).

### surface and panel

`src/surface.rs` and `src/panel.rs`. The read and chat doors for Pulse.

**Surface.**

- Five POST routes sit behind `panel.protect`: `/athanor/v1/chat/snapshot`, `/chat/say`, `/room/state`, `/continuity/status`, and `/continuity/write` (`surface.rs:16-20,34-44`; `server.rs:293`).
- `chat/snapshot` returns the room, the messages, and the drafts (`surface.rs:56-64`).
- `chat/say` returns the room, `accepted`, `repeated`, and the message. The author is `identity.operator` from the room store. The say publishes one delta (`surface.rs:66-111`).
- `room/state` returns the room, the operator, the spirit, this room's presences, and a chat summary of entries and last time (`surface.rs:113-145`).
- Each presence in `room/state` carries its session, spirit, and operator (`surface.rs:134-137`). Any bearer holder can read them; see [`LIMITATIONS.md`](../../docs/LIMITATIONS.md#8-known-defects-and-surface-gaps).
- `routingMode`, `recallPolicy`, and `modelDefault` appear only when the room root carries them (`surface.rs:153-169`).
- A room root that names a foreign room is refused with 503 (`surface.rs:120-129`).
- `continuity/status` and `continuity/write` read and write room continuity state (`surface/continuity.rs`).

**Panel.**

- Seven POST routes read House state: `docket/board`, `hallway/inbox`, `hallway/messages`, `docket/evidence`, `memory/timeline`, `memory/read`, and `lesson/timeline` (`panel.rs:37-43`).
- No route writes. Response bodies are the substrate's own.
- Identity comes from `HostConfig`, never from the request. Board, inbox, and evidence inject the room, spirit, House id, and the session `host:<room>`.
- `hallway/messages` injects the room only.
- `memory/timeline` and `memory/read` inject `MemoryReader` (`room` and `operator` from `HostConfig`, `panel.rs:129-134,344-387`) to enforce room (`room` plus `house`) and SQL operator visibility; `memory/timeline` refuses foreign `room` filters with `403 foreign_room`. Only `lesson/timeline` carries no identity parameters (`panel.rs:389-405`).
- A substrate refusal passes through. The panel adds and hides nothing.
- Without a database pool the panel returns 503 `panel_database_unavailable` (`panel.rs:254-401`).

**Shared gates.** Panel and surface routes need the bearer token and refuse a query string. They allow 4 concurrent operations, then return 429 `panel_busy` (`panel.rs:220`). The body limit is 64 KiB.

### insula

`src/insula.rs`. The observability door of the Host.

- Six POST routes: `insula/events`, `vitals`, `trace`, `retention`, `spans`, and `unverified-exit` (`insula.rs:27-38`).
- The bearer guards all six routes. A query string is refused with `unexpected_query` (`insula.rs:366`).
- The routes allow 4 concurrent operations, then return 429 `insula_busy` (`insula.rs:369`). Without a database pool they return 503 `insula_unavailable`. The body limit is 512 KiB. A batch holds 1 to 128 events.
- A vitals window holds at most 366 days. A read limit stays below the substrate cap. A trace id must be a canonical UUID.
- The room and the House come from the binding, never from the caller.
- The only database write is `ingest_batch`. It inserts into `insula.log` and upserts `insula.vitals_minute` (`insula.rs:412`). The other five routes read.
- Trace rows and unverified-exit rows carry session ids (`insula.rs:638`).
- Each route opens a span and ends it with an outcome class.
- `health()` feeds the `insula` field of `GET /health` (`server.rs:324`).

### viewport

`src/viewport.rs` owns the final Recall presentation.

- Automatic mode requires candidate-specific exact evidence or meaningful lexical matches.
- `AutomaticJudged` accepts active Jev relevance selections within the same automatic payload limits.
- Both automatic modes exclude raw semantic and content fallback.
- One named canon match does not admit unrelated memory candidates.
- Candidate and canon identities are unique within each presentation.
- Earlier exposure does not prevent a record from entering a later current snapshot.
- Automatic mode keeps at most five candidates and six canon rows.
- Candidate passages retain their source coordinates.
- Manual mode retains complete selected record bodies and explicit overflow warnings.
- `found` describes the evidence actually presented.

### policy

`src/policy.rs` owns retrieval actions for each sender session.
`src/recall_plan.rs` forms bounded, source-grounded alternatives.

- Plans can request search, reuse, or skip.
- Contextual plans retain natural query wording and at most 16 subject terms.
- Query text contains at most 1,024 Unicode scalar values.
- The session retains an actual user-origin subject across chained follow-ups.
- A substantive new subject can replace that subject even when retrieval is skipped.
- Generated turns cannot create user-origin subjects.
- Quiet, explicit references, recovery, identity, and project boundaries retain precedence.
- Refreshes retire prior working evidence before retrieval.
- Failed refreshes record degradation and leave no current working evidence.
- Existing staleness checks use eight turns or 4,096 additional estimated tokens.
- Compaction clears the evidence snapshot and records bounded recovery terms.
- Context format 2 removes obsolete topical frame content while preserving valid room identity.

### routing and dispatch

`src/routing.rs`, `src/routing/dispatch.rs`, and `src/routing/spellbook.rs` own worker lanes, the effective spellbook, and dispatch packets.

- `house_dispatch` takes exactly one lane or one familiar (`routing.rs:409-470`).
- A constant table holds 4 lanes: `smol-scout`, `smol-executor`, `tester`, and `verifier`.
- Each lane fixes the OMP agent, the model role, the tools, editing, the allowed context modes, and whether acceptance is required.
- Advisor is listed with `dispatchable: false`. It is a review channel, not a lane (`routing.rs:193-208`).
- Dispatch only validates and packages. Every receipt carries `executed: false`, so a refused request still gets a receipt (`dispatch.rs:181,458`).
- An accepted packet is `spawnPacket { tool: "task", args }`. The Host never spawns a worker (`dispatch.rs:459`).
- Dispatch checks the lane, task, scope declaration, required acceptance, exact targets for editing lanes, and allowed context modes. A project or room-only declaration travels on its individual task. Additional caller-supplied lessons are not proof: [worker enrollment](../../docs/LESSONS.md#worker-stage-admission) independently obtains required project stages before a worker can start.
- Table `spellbook_pages` holds one page for each scope (migration 0049). Scope `house` is the shared page. Every other scope is a room key.
- A page is one JSON document with the old `spellbook.json` shape. A page that does not parse refuses with its scope.
- The requester's room `R` is this Host's configured room. Callers do not name it.
- Page keys come from the `R` page over the `house` page. Missing keys inherit shared values. Local keys replace whole values, including empty strings and lists.
- Explicit null fields receive a refusal instead of silently inheriting shared values.
- Familiar precedence by `id`, highest first: `R`, then `house`, then every other room. An `R` entry replaces the `house` entry with the same `id` whole.
- Duplicate ids within a page receive a refusal before overlay can hide them.
- The `R` and `house` book validates as one book. Its errors refuse the whole book. `ompAgent` and `modelRole` must appear together.
- An explicit empty familiar list clears inherited `house` familiars. It is valid.
- Another room's familiar joins only when `R` and `house` do not define its `id`. Each one validates alone. An invalid one is left out with a warning that names its scope. It never refuses the `R` book.
- Two or more other rooms that define one `id` make it contested. The book leaves it out and names every scope.
- A lookup key that `R` and `house` own always wins. Two or more other familiars that claim one key make that key contested. Their other keys still work.
- Dispatch by a contested id or key is refused: "Define it in this room or in the house to choose."
- Each familiar in a receipt carries `origin`, the scope that defined it. A page that names `origin` is refused.
- The dispatch receipt's `spellbook` identity comes from the familiar's origin page over the `house` page.
- No database or a failed query refuses the book with "Spellbook unavailable: …".
- The Host adds the effective `guide` to its prepared `room-context` block. A refused or unavailable book adds a warning. A missing book adds nothing.
- A local empty guide removes the shared guide. Organ authorization remains unchanged.
- `familiar_dispatch` sets the lane from the spellbook. Only `house_dispatch` reaches it; no socket command calls it directly.
- The socket serves `RoutingStatus`, `RoutingDispatch`, `FamiliarStatus`, and `SpellbookWrite`.
- `familiar_status` reports ordered `sources` entries with `layer` (`room`, `house`, or `other`) and `scope`. It also reports `warnings`, `contested`, and `pages`: the stored `house` and `R` pages, or null.
- `SpellbookWrite { scope, page }` replaces one page whole in one transaction. Only scope `R` or `house` is allowed.
- An `R` page must validate over the `house` page. A `house` page must validate alone. It must not break a room page that validates over the current `house` page. The refusal names each room that would break.
- The write receipt carries `ok`, `scope`, `errors`, and the familiar status for `R` after the write.

### config

`src/config.rs`. The shared House settings and per-room Host settings.

- `HouseConfig` (`config.rs:55-64`) holds the settings shared by every room so the Host can start with zero rooms: `bind`, `bearer_token`, `house_id`, `database_url`, `nats_url`, and `nats_auth`.
- `HostConfig` (`config.rs:117-136`) holds `bind`, `bearer_token`, `room_dir`, `state_dir`, optional `house_dir`, `house_id`, `room`, `spirit`, `session`, `database_url`, `nats_url`, `nats_auth`, `knock_autonomy`, and optional `operator`.
- The caller builds both structs. The production builder is `host_rooms()` in `athanor-install` (`crates/athanor-install/src/app.rs:76-109`).
- The only environment variable it reads is `ATHANOR_HOST_KNOCK_AUTONOMY` (`KNOCK_AUTONOMY_ENV`, `config.rs:4,22-41`).
- `KnockAutonomy` accepts exactly `off` or `claim`. An absent value means `claim` (`config.rs:22-41`).
- `HouseConfig::validate` and `HostConfig::validate` require a loopback bind, non-blank token and `house_id`, and a bounded `nats://` URL without whitespace when set (`config.rs:91-114,164-187`).
- `HostConfig::validate` also requires a safe non-reserved room key (`crates/protocol/src/contract.rs:34-43`), a valid `OperatorKey` when `operator` is set, and non-blank `spirit` and `session`.
- `HostConfig::house_folder` resolves `house_dir` or falls back to `<room_dir>/../house` (`config.rs:147-149`).
- The room-state path is `room_dir/.omp/runtime/athanor-house-state.json`. The scope is `room:<room>:recall_policy` (`config.rs:139-153`).
- AKASHA is on when `database_url` or `nats_url` is set. The production builder always sets both (`config.rs:155-157`; `crates/athanor-install/src/app.rs:82-89`).
- The installer writes `runtime.json` `hostPort` as `DEFAULT_HOST_WS_PORT` (`crates/athanor-install/src/installer.rs:1363`).

### store

`src/store.rs`. Durable state on disk.

- `RoomStateStore` validates the configured room and current identity.
  An absent embodiment field can use the configured agent.
  A malformed identity receives a refusal.
- `fresh_room_state` initializes a clean room state document (`src/lib.rs:26`).
- Native room mutations and policy writes share the same room mutex.
  Atomic writes preserve unrelated fields and the manual spirit body.
  Legacy filename migration runs before the initial store load.
- `HostDurableStore` keeps three files in `state_dir` (`store.rs:488-515`):
  - `recall-policy-cursor.json` holds the projection id, the version, the sequence, and the state hash.
  - `recall-policy-receipts.json` holds the idempotency key, the body hash, the outcome, and the store time. It keeps at most 512 receipts and drops the oldest.
  - `recall-policy-sessions.json` holds the recall policy session of each sender session.
