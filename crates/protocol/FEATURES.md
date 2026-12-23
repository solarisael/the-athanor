# protocol

The wire shapes that cross a process boundary. The Host WebSocket carries one JSON command in each text frame (`crates/host/src/server.rs:469-525`). This crate converts the shapes into `hearth` requests.

`src/lib.rs` declares `contract`, `failure`, `harness`, `host`, `launch`, `organ`, and `restart` (re-exporting `contract`, `failure`, and `host` at crate root). Each section below names one concern. A section that points at `src/lib.rs` names a concern that stays in the crate root.

### mod host (src/host.rs)

The Host command socket. One file holds `HOST_API_VERSION = 3` (`host.rs:15`), `HOST_SCHEMA_VERSION = 1` (`host.rs:14`), the projection constants, the recall policy wire, the chat shapes, the Presence wire, the client command parser, and the projection events.

**Commands and projections.** Every command carries `CommandMeta`. `command_projection` maps each command type to the projection that owns it (`host.rs:918-951`). `RawClientCommand::meta` refuses a known type that carries another projection. The type match in `parse_client_command` refuses an unknown type (`host.rs:1364`). `ClientCommand` has 40 variants (`host.rs:1042-1203`). Fourteen projections exist:

| Projection | Commands in | Events out | Lines |
|---|---|---|---|
| `recall_policy` | Subscribe, Resync, SetRequestedMode, JudgedMode, Evaluate, CompleteRefresh, FailRefresh, InvalidateAfterCompaction, Acknowledge | SnapshotEvent, DeltaEvent, CommandOutcomeEvent | 69-86, 1043-1077, 2024-2177 |
| `context` | AnalyzeContext, ApplyRecallViewport, PrepareContext, ContextLessonPlan | ContextAnalysisEvent, ContextViewportEvent, `athanor.context.prepared`, `athanor.context.lesson_planned` | 21-26, 108-111, 1078-1202, 1901-1913 |
| `hallway` | ProjectHallwayInbox, ClaimHallwayKnock, SettleHallwayKnock | HallwayInboxProjectionEvent, HallwayKnockClaimedEvent, HallwayKnockSettledEvent | 27-36, 495-502, 1915-1935 |
| `akasha` | AkashaRecallQuery, AkashaLessonQuery | AkashaRecallResultEvent, AkashaLessonResultEvent | 38-43, 503-511, 1939-1952 |
| `presence` | PresenceOpen, PresenceCompile, PresenceSettle, PresenceClose | PresenceResultEvent | 44-53, 1106-1121, 1954-1959 |
| `routing` | RoutingStatus, RoutingDispatch, FamiliarStatus, SpellbookWrite | RoutingResultEvent | 54-59, 1122-1137, 1961-1966 |
| `lineage` | NormalizeLineage, SettleLineage | LineageResultEvent | 60-63, 1138-1145, 1968-1976 |
| `shell` | LogConversation, PlanTriggerLessons, BraidTriggerLessons | ShellResultEvent | 64-68, 695-742, 1981-1986 |
| `chat` | ChatSubscribe, ChatSay, ChatTurn, ChatDraft | ChatEvent (snapshot or delta), command accepted or refused | 87-95, 1164-1178, 1991-1998 |
| `paper_boat_receipt` | PaperBoatReceiptSubscribe | PaperBoatReceiptEvent | 18-20, 1046-1048, 2190-2195 |
| `room` | RoomState | `athanor.room.state_result` | 96-98, 1179-1182 |
| `organ` | OrganCall | `athanor.organ.result` | 99-101, 1183-1186 |
| `judgment` | JudgmentRun | `athanor.judgment.result` | 102-104, 1187-1190 |
| `lifecycle` | LifecyclePlan | `athanor.lifecycle.result` | 105-107, 1191-1194 |

- `AkashaLessonQuery` takes the room from the binding, not from the payload (`host.rs:503-511`).
- `SettleHallwayKnock` carries the knock identifier, the outcome, and an optional reason (`host.rs:495-502`).
- `RoutingDispatch` and `FamiliarStatus` carry no room directory. The Host uses its own configured room.
- `SpellbookWrite` (`athanor.spellbook.write`) carries `{scope, page}` in `routing_request`.
- `PrepareContext` (`athanor.context.prepare`) and `ContextLessonPlan` (`athanor.context.lesson_plan`) carry Host-orchestrated context and lesson-guard requests under the `context` projection (`host.rs:108-111,1195-1202`).
- `SystemPromptAppendix` (`host.rs:160-164`) carries `{text, hash, mode}` for the frozen session-level system prompt appendix.
- `TurnMessage` (`host.rs:169-174`) carries `{text, hash, customType}` for per-turn observational context, stamped with `TURN_CONTEXT_CUSTOM_TYPE` (`"athanor-turn-context"`, `host.rs:112`).

**Metadata.**

- `CommandMeta` carries the sender room, the sender spirit, the sender session, the correlation chain, the scope, the visibility, and the authority class (`host.rs:894-914`).
- `CommandMeta` and `EventMeta` carry no sender operator (`host.rs:894-914,2000-2022`).
- A parse failure keeps the message identifier and the idempotency key, so the Host can still answer (`CommandParseError`, `host.rs:1253-1277`).
- `COMMAND_REFUSED` (`athanor.command_refused`) is the refusal kind for a frame whose command type no projection owns (`host.rs:17`).
- `ChatEvent` flattens `EventMeta` (`host.rs:1991-1998`).
- A source record reference names a record type and a record identifier (`host.rs:464-468`).

**Chat.**

- `ChatAuthor` is `Operator` or `Spirit`. It names a side, not an identity (`host.rs:744-750`).
- `ChatMessage` carries the sequence, the author, `author_name`, the text, the time, the turn identifier, the steps, the thinking, and the outcome (`host.rs:810-833`). On an operator line, the turn identifier is the say identifier.
- `ChatStep` carries the tool call identifier, the tool, a summary, a status, the start time, and an optional elapsed time. The status is `Running`, `Ok`, or `Error` (`host.rs:752-773`).
- `ChatOutcome` is `Complete`, `Error`, or `Aborted`. `Complete` is the default (`host.rs:775-808`).
- `ChatDraft` is the live spirit line: the turn identifier, `author_name`, the text, the steps, the thinking, and the time (`host.rs:835-846`).
- A say is `{room, text, say_id}` and nothing else (`ChatSayPayload`, `host.rs:848-856`).
- A turn and a draft carry the spirit side: the room, the turn identifier, `author_name`, the text, the steps, and the thinking. A turn adds the outcome (`host.rs:858-888`).
- A say needs a non-blank room, text, and say identifier. A turn and a draft need a non-blank room and turn identifier. A subscribe refuses any chat payload (`host.rs:1773-1820`).
- `ChatMessage.author_name` is the only person-shaped field on an operator line. The Host fills it; see [`LIMITATIONS.md`](../../docs/LIMITATIONS.md#4-identity).

**Presence.**

- The Presence request and result types come from `summoning::presence` (`host.rs:9-12`).
- A raw command has four optional slots: open, compile, settle, and close (`host.rs:640-655`).
- The parser refuses more than one Presence payload, and a payload sent under the wrong command type (`host.rs:1480-1565`).
- `PresenceResultEvent` carries the metadata and one `PresenceResult` (`host.rs:1954-1959`).

**Recall policy.**

- `RecallRequestedMode` holds five requested modes: `auto`, `conversation`, `work`, `mixed`, and `quiet` (`host.rs:115-134`).
- `RecallResolvedMode` resolves into four modes: `conversation`, `work`, `mixed`, and `quiet` (`host.rs:137-156`).
- A policy decision returns one action: none, clear, refresh, or clear then refresh (`crates/host/src/policy.rs:274-284`), stating whether it clears the working set and whether it refreshes.
- `RecallPolicyState` reads legacy snake_case receipts and writes camelCase (`host.rs:188-201,2200-2218`).
- `RecallPolicyMutation` lists only changed fields as `field_update` mutations over 11 recall policy fields (`host.rs:2032-2104`).

**Shell and receipts.**

- The conversation request carries the session identifier, the operator, the spirit, and a persist flag. A replayed session observes turns without making them durable (`host.rs:695-731`).
- The trigger request carries an optional trigger and the lesson rows the adapter fetched (`ProcessTriggerRequest`, `host.rs:733-742`).
- `PaperBoatReceiptEvent` carries a snapshot identifier and a state. The state carries a status, an optional receipt, and an optional diagnostic (`host.rs:2179-2195`).
- A boat receipt has four states: pending, delivered, degraded, and refused (`host.rs:2171-2177`).

### mod failure (src/failure.rs)

Typed failure contract on the Host wire, re-exported at the crate root.

- `FailureClass` is a closed 12-variant snake_case enum: `InputRefused`, `NotPermitted`, `Conflict`, `OutcomeUnknown`, `NoConnection`, `ProviderBusy`, `ProviderDown`, `Deadline`, `BudgetExhausted`, `InvalidResponse`, `Configuration`, and `Internal`.
- `FailureClass::retryable()` returns true for `NoConnection`, `ProviderBusy`, `ProviderDown`, and `Deadline`.
- `Failure` carries `class`, `code`, `message`, ordered `hops` (`Vec<FailureHop>`), and optional `details`. `Failure::new` captures the caller's crate layer, file, and line as its first hop.
- `FailureHop` records `layer`, `file`, `line`, `op`, and optional `observed`.
- `Failure::retryable()` returns true for retryable classes plus `room_state_unavailable`.

### mod launch (src/launch.rs)

One-use launch manifests for Host-driven terminal relaunches (`athanor launch-session --manifest <path>`).

- Constants: `LAUNCH_SESSION_MODE = "launch-session"`, `MANIFEST_FLAG = "--manifest"`, `MANIFEST_FORMAT = 1`, `MANIFEST_DIR = "portable-launch"`, `MANIFEST_MAX_BYTES = 64 KiB`, and `MANIFEST_TTL_SECS = 120`.
- `LaunchManifest` carries `format`, lowercase hyphenated UUID `launchId`, `expiresAtUnix`, absolute `program`, bounded `args` (at most 256), absolute `cwd`, and `environment`.
- `ROOM_ENV` requires all four room variables (`ATHANOR_CLIENT_ROOM_DIR`, `ATHANOR_HOST_URL`, `ATHANOR_HOST_TOKEN`, `ATHANOR_HOST_HOUSE_ID`).
- `PROFILE_ENV` allows only the four OMP profile variables (`PI_CODING_AGENT_DIR`, `OMP_PROFILE`, `PI_PROFILE`, `PI_CONFIG_DIR`), validated by `validate_profile_value`.
- `CLEARED_ENV` names `ATHANOR_KEEPER_INSTANCE_ID`, removed so a relaunched harness is never mistaken for a keeper child.

### mod organ (src/organ.rs)

Typed native organ dispatch wire carried by `OrganCall`.

- `OrganOperation` is a 59-variant snake_case enum spanning canon, memory, paper boats, recall, vault recall, anamnesis, lessons, design documents, entity resolution, hallways, docket quests, restarts, worker lifecycle, Orihon (`orihon`, `unfold`, `orihon_capture`, `orihon_mode`, `orihon_turn`, `orihon_zoom`, `orihon_date`), GIGA, substrate health, and the 8 House spell operations (`SpellList`, `SpellUpsert`, `SpellTierChainsResolve`, `SpellTierChainUpsert`, `SpellCastRecord`, `SpellCastsList`, `SpellEvalRecord`, `SpellEvalLatest`).
- `OrganTargetScope` selects `Room` (default) or `House`.
- `OrganRequest` pairs `operation`, raw JSON `params`, and `target_scope`, denying unknown fields.
- `OrganOperation::method()` maps each variant to its substrate method name; `OrganOperation::is_read_only()` identifies the 20 read-only operations that the Host WebSocket may cancel on disconnect.

### mod restart (src/restart/mod.rs)

The self-restart wire, protocol version 1 (`restart/mod.rs:1-6`). Consumers reach it as `protocol::restart::...`, not through a flat re-export (`lib.rs:5-7`).

- The only harness is `Omp` (`restart/mod.rs:30-32`).
- A restart mode is `Resume` or `Fresh` (`restart/mod.rs:36-39`). `Resume` is a spirit that restarts its own session, not a client that picks a session.
- Consent comes from the operator's standing policy or from an operator approval (`restart/mod.rs:43-46`).
- An intent moves through `Requested`, `Claimed`, `Exiting`, `Relaunching`, `Verified`, `Failed`, and `Expired` (`restart/mod.rs:52-60`).
- A transition targets `Exiting`, `Relaunching`, or `Failed` (`restart/mod.rs:67-71`).
- A request carries the harness, the workspace, the mode, an optional session identifier, a reason, the consent source, the requester room, spirit, and session, a capability, and an idempotency key (`restart/mod.rs:204-224`).
- A claim carries the intent, the claimant, a capability, and an idempotency key (`restart/mod.rs:241-248`).
- The claim capability is a declared deviation from contract v1 (`restart/mod.rs:244-247`).
- A transition carries the intent, an optional claim token, an optional requester session, an optional capability, the target state, and an optional detail (`restart/mod.rs:262-280`).
- A verify carries the intent, the successor session, the successor proof, the room, the spirit, and a capability (`restart/mod.rs:323-334`).
- A status read carries the workspace and an optional intent (`restart/mod.rs:350-357`).
- A request receipt returns the intent, the state, and the expiry. A claim receipt returns the claim token, the claim epoch, and the stage deadlines (`restart/mod.rs:372-396`).
- A transition receipt returns the state and an optional successor proof. A status receipt returns the workspace and an optional intent with its deadlines (`restart/mod.rs:400-446`).
- This crate holds no wire method names for these calls. The module doc points to the substrate and the adapter (`restart/mod.rs:3-6`).

### mod harness (src/harness.rs)

The loopback control wire for the harnesses the app owns.

- A request carries the format, a request identifier, a token, and one command (`harness.rs:14-19`). The token is a loopback process-control secret (`harness.rs:1-4`).
- A command is `List`, `Start`, `Stop`, or `Restart`. Every command except `List` names one harness (`harness.rs:34-39`).
- A harness lifecycle is `Stopped`, `Running`, or `Failed` (`harness.rs:54-58`).
- A status carries the harness identifier, the label, the lifecycle, an optional process identifier, and an optional detail (`harness.rs:62-70`).
- A response carries the format, the request identifier, an ok flag, every harness status, and an optional error (`harness.rs:74-82`).
- An identifier holds at most 128 characters. A detail holds at most 512 (`harness.rs:9-10,124-129`).
- The wire declares no room, no argument, and no session identifier. The module doc says the OMP-specific restart fields stay elsewhere (`harness.rs:4`).

### mod contract (src/contract.rs)

Shared Host address constants. This module declares no types.

- `LOOPBACK_HOST` is `127.0.0.1`. `DEFAULT_HOST_WS_PORT` is 8787. `DEFAULT_HOST_WS_PATH` is `/athanor/v1/ws`. `DEFAULT_HOST_URL` is declared beside them (`contract.rs:18-31`).
- `HOST_ROOM_PATH_PREFIX` is `/room/` (`contract.rs:25`). The installer joins the prefix and the path into `/room/<room>/athanor/v1/ws` (`crates/athanor-install/src/omp.rs:71-81`).
- `is_safe_room_key` accepts lowercase letters, digits, and single inner hyphens. It refuses `house` (`contract.rs:34-43`).

### envelope (src/lib.rs, lines 49-60, 933-989, 1718-1770, 2810-2818, 2847-2855, 2921-2930)

- The protocol version is 1. A request with any other version refuses.
- A request carries the version, an identifier, a method name, and raw parameters.
- `parse_line` decodes one line. A decode failure returns a malformed error.
- A response carries exactly one branch: a result or an error. Both branches or neither branch refuses.
- The reader rejects any extra key beside `result` and `error`.
- `success` and `error` build the response and stamp the version.
- The protocol error has four kinds: malformed, version mismatch, unknown method, and invalid parameters.
- Each kind maps to a stable error code, and all four are not retryable.
- The error body keeps `details` as raw JSON, so an older producer stays readable.

### request_parsing (src/lib.rs, lines 2532-2818)

- Twenty-five accessors turn one envelope into one domain request (plus `parse_line`).
- Each accessor checks the version first, then the method name, then the parameters.
- A wrong method name returns an unknown method error and keeps the name.
- Parameter decoding failures become invalid parameter errors, and keep the decoder message.
- Every parameter shape denies an unknown field, so a typed field can never pass silently.
- The health accessor also checks that the backup age is finite and above zero.

### diagnostics (src/lib.rs, lines 990-1474)

- Typed diagnostics ride inside the version-1 `details` object, so an older reader keeps working.
- A category names the broad failure area. Twelve categories exist.
- A stage names the exact point of failure.
- An owner names the component, and may add a path and a symbol.
- Evidence carries a kind, a summary, and machine-readable data.
- A target names an exact thing to inspect. Seven target kinds exist, from a file to a service.
- A next check gives one ordered follow-up action, with an optional target and an expected value.
- An execution record answers three questions: did the request dispatch, what happened to the write, and is a retry safe.
- The write outcome has four values: not started, rolled back, committed, and unknown.
- The retry policy has four values: safe now, after a change, reconcile first, and never.
- Unknown detail keys survive a decode and a re-encode.
- Every builder redacts. A caller cannot leak a secret by accident.
- Text redaction catches a bearer token, a basic credential, an authorization header, a token parameter, a password parameter, and an authenticated URL.
- Key redaction catches 13 exact key names, and any key that ends with password, secret, or token.
- Redaction walks arrays and nested objects.

### giga_wire (src/lib.rs, lines 2931-4475)

- One macro guards each known string. A parameter decode fails when the domain rejects the value.
- Ten guarded strings exist: visibility, source type, event type, risk, candidate kind, authority, review state, finish outcome, queue state, and promotion authority.
- `RequiredNullable` states the difference between a missing field and an explicit null.
- Eight lifecycle parameter shapes match the eight domain event types.
- The lifecycle enum decodes without a tag, so the field set selects the shape.
- Twelve GIGA requests cross this wire: ingest, conversation ingest, claim, finish, replay, queue maintenance, review, tool review, promote, tool promote, candidate list, and health.
- Two promote paths exist: the strict one, and the tool one that reads a target by kind.
- An ingest result reports a disposition, and writes it as two booleans for an older reader.
- A candidate store result reports its disposition the same way.
- The health result reports whether GIGA is on, whether the store answers, the queue depth, counts by kind and state, and the classifier identity.
- Each result converts back from the matching domain receipt.

### remember_wire (src/lib.rs, lines 112-218, 1476-1580, 1772-1908, 2820-2845)

- One parameter shape covers a memory write and all five lesson writes.
- A lesson write and a memory write pick different room key constructors, so only a memory reaches the commons.
- A thread continuation carries the previous memory identifier as text, and converts to a number.
- `MemoryAmendmentParams` carries optional memory amendments on a memory write.
- Defaults exist for the backup flag and the similarity thresholds.
- The result hides the room and the source path for a lesson write.
- The result reports the lesson identifier only when it is not zero.
- The result always states that the authority is Postgres.

### recall_wire (src/lib.rs, lines 220-254, 340-688, 1581-1620)

- Parameters carry the room, the query, both lane counts, both similarity floors, and the decay flag.
- Every count and every floor has a default, so a caller may send only the room and the query.
- The result reports the query, whether anything was found, and the source.
- The result holds six evidence lists: candidates, canon matches, semantic chunks, content chunks, date matches, and query dates.
- A candidate carries its thread neighbours, so a reader can see the thread around a match.
- A canon match carries the entity, and a canon file carries the path.
- Cluster staleness and cluster resonance ride as telemetry beside the results.
- A memory handle lets the caller re-open one exact memory.
- Warnings ride with the result, so a partial answer is still readable.

### recall_presentation (src/lib.rs, lines 697-870)

- The presentation layer is a separate shape from the raw result.
- Every list has a presentation twin: candidate, canon match, raw chunk, date match, taxonomy, cluster profile, cluster resonance, memory handle, and vault.
- A presentation entry states the authority and the superseding identifier, so a reader never treats stale text as current.
- Empty fields drop out of the wire, so a presentation stays small.
- A cluster nudge is a single line of text for the reader.

### recall_viewport (src/lib.rs, lines 689-696, 871-893)

- The viewport runs in two modes: automatic and manual.
- The result keeps the candidates it kept, and lists every suppression with its identity and its reason.
- Diagnostics count what was kept, what was suppressed, and how many times each reason fired.
- The result carries the full presentation beside the viewport decision.

### canon_wire (src/lib.rs, lines 2103-2313)

- `CanonWriteParams` carries the attribution, the pointer files, the aliases, the superseded identifiers, and optional operator-axis fields: `subject`, `scope`, `min_elevation`, and `operator`.
- `CanonReadParams` carries an optional identifier, an optional name, `include_history`, and optional operator-axis fields: `subject` and `operator`. An identifier does not combine with `subject`.
- Identifiers arrive as text and convert to unsigned numbers, so a large identifier survives JSON.
- `CanonEntityResult` carries the whole canon body plus `subject` and `scope`, and the read result may carry its history.
- The write result reports the new identifier and every superseded identifier.

### anamnesis_wire (src/lib.rs, lines 1910-2101, 2856-2919)

- The read limit defaults to 10.
- Write parameters split into add and append. Each converts to its own domain request.
- A repetition parameter shape carries the number, the date, and the three text fields.
- One result shape serves a read, an add, and an append.
- The write result names the operation, so a reader can tell an add from an append.
- The write result always states that the authority is Postgres.

### boats_wire (src/lib.rs, lines 79-110, 2315-2530)

- Sleep parameters carry the room, the body, and a backup flag that defaults to on.
- Wake parameters carry only the room.
- `PaperBoatWakeResult` carries optional `author: Option<PaperBoatAuthor>` (`PaperBoatAuthor::Operator { name }`) to distinguish operator-authored handoffs from spirit continuity.
- `format_paper_boat_wake_context` builds a ready-to-read wake context with distinct orientation text for operator-authored boats versus lived spirit continuity.
- The wake body clips at 6000 characters, and says how many characters it dropped.
- An unboated memory raises a stale boat warning inside the wake context.
- The warning lists each unboated memory by identifier and title, and tells the reader to recall them first.
- The wake result says when the unboated list truncated.

### cluster_wire (src/lib.rs, lines 302-339, 895-931, 1621-1716)

- Parameters carry the room, the operation, a dry run flag, an if-stale flag, and a cluster count that defaults to 8.
- The operation text converts into a check request or a rebuild request.
- The result reports the operation, whether it was a dry run, and whether it rebuilt.
- The result carries the staleness numbers and every cluster summary.
- Telemetry shapes let a recall answer carry the same staleness numbers.
- A unit fraction reader refuses a value that is not finite and between 0 and 1.

### vault_recall_wire (src/lib.rs, lines 256-300)

- Parameters carry the room, the room directory, the query, and an optional `limit`.
- The room, directory, and query must carry text. A blank value returns an invalid parameter error that names the field.
- These parameters convert into `vault::VaultRecallRequest`.

### substrate_wire (src/lib.rs, lines 66-77, 2790-2809)

- Health parameters carry a skip flag for embedding and a maximum backup age that defaults to 24 hours.
- The backup age must be finite and above zero.
- Migration parameters are empty, and deny every field.
- Neither family has a result shape here. The caller builds its own answer.
