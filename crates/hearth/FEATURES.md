# hearth

Domain rules and invariants for the House. This crate holds no input and no output: it never reads a file, a socket, a database, or a clock.

`src/lib.rs` exports `SUBSTRATE_SCHEMA_VERSION` (`51`) and declares 20 domain modules. Each section below names one module.

Anamnesis and Paper Boat live in `summoning`.

### authority (src/authority.rs)

- `authorize` gives full authority only when the House runs in full mode and health is healthy.
- Full mode with an unhealthy verdict refuses. The refusal keeps the health reason.
- Degraded mode always refuses. Health does not change this.
- Base mode always gives base authority. Health does not change this.
- `HealthVerdict` carries the reason as text beside the unhealthy state.

### room_key (src/room.rs)

- A room key accepts lowercase letters, digits, and single hyphens.
- A room key refuses a leading hyphen, a trailing hyphen, and a double hyphen.
- The `house` commons key is reserved. A plain `new` call refuses it.
- Three named constructors open the commons: `for_memory_write`, `for_canon`, and `for_anamnesis`.
- A lesson write refuses the commons even when the key was opened for a memory write.
- The key prints as its raw text.

### domain_error (src/error.rs)

- One enum (`DomainError`) holds all 40 refusals the domain makes.
- Most variants name the exact field and the exact reason.
- Each variant writes one operator-readable line.
- The enum is a standard error type, so callers can chain it.

### backup (src/backup.rs)

- `BackupOutcome` has four states: `Skipped`, `Fresh(FreshDump)`, `Ok(BackupReceipt)`, and `Failed(BackupFailure)`.
- `BackupReceipt` validates a non-empty dump path, a 64-character hexadecimal SHA-256 digest, byte count, elapsed milliseconds, and the `pg_dump` tool route.
- `FreshDump` records a recent covering dump path, its age in seconds, and its freshness bound in hours.
- `BackupFailure` carries one of seven mechanical `BackupFailureCode` variants (`pg_dump_not_found`, `pg_restore_not_found`, `backup_error.config`, `backup_error.state`, `backup_error.io`, `backup_error.command`, `backup_error.manifest`).
- Failure details collapse to one line capped at `MAX_BACKUP_DETAIL_BYTES` (512) and strip URL credentials.

### operator (src/operator.rs)

- `OperatorKey` validates an operator identifier with the same safe slug rule as room keys.
- `MemoryScope` has three values: `Company` (every reader), `Up` (writer and readers above in the writer's unit), and `Private` (writer only).
- `MemoryScope::default_for` chooses `Up` when an operator exists and `Company` when no operator is set.

### remember (src/remember.rs)

- Six write kinds exist: memory, and lessons for coding, projects, writing, design, and audio.
- `is_lesson` separates a lesson write from a memory write. Only the memory write may reach the commons.
- A memory write carries a source path, threads, thread continuations, superseded identifiers, optional `amends` (`MemoryAmendment`), an optional `OperatorKey`, a `MemoryScope`, and a backup flag.
- Each `MemoryAmendment` binds a positive target memory identifier, a required `changed` note, and an optional `keeps` note, each capped at `MAX_AMENDMENT_CHARS` (500 characters).
- A memory write keeps `MemoryScope::default_for` unless the caller sets an explicit scope.
- A lesson write carries shape, voice, register, scope, project, proof pattern, trigger context, and example text.
- A lesson write also carries language keys, technology keys, thread keys, and tags.
- A lesson write carries its trigger columns as a `LessonTriggerSpec`.
- Eligibility keys must be slugs. The rule matches the room key rule.
- Duplicate eligibility keys collapse. Order stays stable.
- Each list field holds at most 64 values.
- The receipt reports the memory identifier, the lesson identifier, durability, and warnings.

### recall (src/recall.rs)

- A request holds two retrieval lanes: semantic and content.
- Each lane carries its own count and its own minimum similarity.
- Each count must be a positive unsigned 32-bit integer.
- Each minimum similarity must be finite and between 0 and 1.
- A blank query refuses.
- Temporal decay stays off. `with_temporal_decay` turns it on.

### canon (src/canon.rs)

- A write never overwrites. `supersedes` names the predecessors.
- Superseded identifiers sort, deduplicate, and must all be positive.
- Authority has three states: active, superseded, and archived.
- Attribution is mandatory. Both the actor and the origin must carry text.
- Canon may be room-local or shared in the commons.
- A write carries optional operator-axis fields: `writer` (`OperatorKey`), `subject` (`OperatorKey`), `scope` (`CanonScope`: `Company`, `Up`, or `Private`), and `min_elevation`.
- A read selects one positive identifier, one named entity, or one `subject` (`CanonReadRequest::for_subject`), and carries an optional reader (`with_reader`). An identifier does not combine with a subject.
- A read may also ask for the retained history.
- A pointer names a file and an optional line range. The start must not exceed the end.
- Text fields trim. Blank text refuses.
- Each list field holds at most 64 unique values.
- A summary date must use the `YYYY-MM-DD` shape.
- The receipt reports the new entity identifier, the superseded identifiers, and the attribution.

### cluster (src/cluster.rs)

- Two requests exist: check and rebuild.
- A rebuild carries an execution choice and a freshness policy.
- The cluster count must be between 1 and 128.
- Staleness is a rule, not a guess. No build at all is stale.
- New chunks make the store stale at 5 percent unseen, at 250 chunks, or at 7 days of age.
- The unseen fraction must be finite and between 0 and 1.
- A cluster summary needs a label with text.
- Four outcomes exist: checked, skipped as fresh, dry run, and rebuilt.

### giga (src/giga/)

- The review state machine holds 10 states. `can_transition` allows only the legal moves.
- An illegal move refuses and names both states.
- A candidate carries pointer-only authority. A candidate is never evidence.
- A review must keep exact sources. An empty source list refuses.
- A promotion review needs a target.
- A merge review needs a target and at least two distinct candidates, including the candidate itself.
- A correction and a supersede both need a target and at least two sources: the new one and the old one.
- A merge target on any other review refuses.
- A promotion accepts only a candidate that is in review.
- A promotion accepts only a payload that matches the candidate kind.
- A project lesson promotion needs operator approval. The consent type cannot exist without it.
- A promotion refuses a private source that belongs to another room.
- A promotion refuses a repeated source identity.
- Eight lifecycle event types exist, from a conversation window to a manual reprocess.
- A started task needs a proof contract with at least one line.
- A candidate carries scores, scope, a classifier identity, retrieval terms, keys, and an optional expiry.
- A resonance score must be finite, between 0 and 1, and must keep at least one source.
- The queue holds four states: pending, running, succeeded, and failed.
- Queue maintenance runs two operations: check and purge of stuck work.
- Queue maintenance runs for one room or for the whole House.
- One event yields at most 1 candidate, takes at most 5 attempts, and leases for at most 3600 seconds.
- One process reads at most 8 sources, 8000 bytes for each source, and 24000 window bytes.
- Promotion receipts stay separate for a memory, a coding lesson, and a project lesson.
- A receipt needs a positive durable identifier and RFC 3339 timestamps.
- Shared checks cover text with content, string lists, hashes, and RFC 3339 timestamps.

### lesson_triggers (src/lesson_triggers.rs)

- A lesson becomes a trigger when it carries regex conditions or ast-grep patterns.
- This module names what the trigger columns mean. AKASHA owns the compilers and the matcher.
- One lesson carries at most 32 patterns for each axis. An empty pattern refuses.
- Scope tokens say which surfaces a lesson watches: `text`, `tool`, or `tool:<name>`.
- Urgency defaults to block. An empty column means block.
- The cooldown policy decides whether a lesson may fire again. A cooldown must be positive.
- Policy columns without a pattern refuse. A lesson that can never fire is a lie in the store.
- Whether a pattern compiles is not judged here. The write path in AKASHA refuses that before any row is touched.

### context (src/context.rs)

- `classify_retrieval_query` routes a query into lanes.
- Eight lanes exist: lexical, candidates, semantic, content, date, canon, coding lessons, and project lessons.
- The lane set is a bitset, so a route stays small on the wire.
- Recognized entities raise the canon lane.
- Four word tables fence the classifier: memory stopwords, routing stopwords, technical terms, and memory terms.
- Regular expressions find words, code tokens, dates, quoted text, and question shapes.
- Separate expressions find an explicit memory ask, a personal canon ask, and a generic lookup.
- `analyze_context` returns the route, the keyword directives, and the reminders for one turn.
- A context nudge fires on a character band, and never repeats inside the same band.
- A room reminder names the room, the active spirit, and the operator.
- A routing reminder appears only while routing is on.
- `process_trigger` finds a matched process trigger in the prompt.
- An invalid room name silences the reminders.

### hallway (src/hallway.rs)

- Four message requests exist: create, join, post, and read.
- Each request validates its own binding: the room, the spirit, and the session.
- A body holds at most 32768 bytes.
- A hallway allows at most 32 rooms.
- A read returns at most 200 messages. The default is 50.
- An idempotency key must pass its own check.
- A create, a join, and a post each report a disposition, so a repeat is visible as a duplicate.
- The knock policy has two modes: manual and allow list. Manual is the default.
- A knock runs at most 20 turns (`HALLWAY_MAX_KNOCK_TURNS`). The default is 10 (`HALLWAY_DEFAULT_KNOCK_TURNS`). (`src/hallway.rs:9-10`).
- A knock reason holds at most 2048 bytes.
- A knock claim and a knock settle are separate steps.
- A settle carries an outcome from a closed list.
- Receipts carry hand-written readers and writers, so the wire shape stays stable.
- The inbox lists every persistent hallway the room may open, with unread counts and pending mentions.
- The unread count is derived, and is never stored.
- An inbox notification carries enough identity to open and acknowledge the exact thread. Peer prose never crosses in it.

### conversation (src/conversation.rs)

- Turn identity is stable. A derived identity uses the role, the index, and a hash of the text.
- The index is load-bearing. A repeated source identity voids a whole event window.
- A conversation stays fresh while at most one visible turn exists.
- A turn marker makes the transcript append idempotent. An already-durable turn writes nothing.
- The transcript path uses the room directory and the date stamp.
- A user turn is attributed to the operator. Any other turn is attributed to the spirit.
- The source ledger holds private append-only records in the room `giga-sources` directory.
- The ledger lets a worker verify a GIGA event pointer.
- An exact repeat record is idempotent, and writes nothing.
- The same session and message identity with different content refuses.
- The module performs no read and no write, and reads no clock.

### lineage (src/lineage.rs)

- Only a settled quest leaves lineage. The terminal statuses are completed, failed, and aborted.
- A non-terminal quest and an empty quest leave nothing behind.
- The dedupe key is one memory for each parent tool call and result.
- `quest_domain` reads the domain out of the task text.
- The report path sits beside the child session file.
- Slugs and path tails keep a memory title short and stable.
- A batch normalizes into a list of memories in one call.

### triggers (src/triggers.rs)

- No trigger means no braid. An unmatched turn queries nothing.
- A matched trigger plans exactly one query: the coding family, the process shape, and a limit of 12.
- An empty lesson answer braids nothing.
- An answered trigger braids each lesson into one hidden reminder.
- The braid shows the identifier, the title, the lesson, the proof pattern, and the trigger context.
- A blank field drops out of the braid.

### orihon (src/orihon/)

- Defines the pure Orihon recording and live-folding contract without I/O (`DIRECTORY = "orihon"`, `MAX_BATCH_RECORDS = 64`, `MAX_READ_RECORDS = 200`, `ECHO_CHARACTERS = 30_000`, `MAX_CHILDREN = 16`).
- `Mode` holds three recording modes: `Off`, `Log` (default), and `Fold`.
- `RecordingState` holds the active `mode`, `generation`, `generation_start_seq`, and optional `FolderSettings`.
- `FolderSettings` names the `model`, `FolderBackend` (`Local` or `Hosted`), and optional non-secret `FolderRuntime` launch identity.
- Defines record `Kind` (`User`, `Talk`, `Tool`, `Echo`, `Work`, `Note`), `CaptureRecord`, `CaptureBatch`, `ReadRequest`, `Record`, `CaptureReceipt`, `Reconciled`, `ReadReceipt`, and live tree contracts in `src/orihon/live.rs`.

### spells (src/spells.rs)

- Owns pure validation and domain types for portable House spells (`HOUSE_SCOPE = "house"`, `MAX_RECALL_BP = 10_000`).
- `validate_portable_tier` requires lowercase kebab-case capability tier slugs and refuses raw provider or model identifiers containing `/` or `:`.
- `validate_spell_version` accepts positive integers or valid SemVer strings; `validate_git_sha` requires 7 to 40 lowercase hexadecimal characters.
- `SpellClass` defines `MapReduce` and `StatefulWorkflow`; `ProofChecker` defines `FileQuote`, `CommandRepro`, `BrowserWalk`, and `RepoDiff`.
- Models `SpellDefinition`, `TierChain`, `SpellCastInput`, `CastOutcome`, `ModelHonesty`, `SpellEvalRunInput`, and `EvalVerdict`.

### worker_lifecycle (src/worker_lifecycle/)

- Single pure owner of task-lineage continuity and ownership rules shared by AKASHA PostgreSQL storage and the Host Vault journal.
- Worker instances move monotonically through `working -> wrapping -> handoff_only -> retired`.
- Thresholds and bounds: `WARN_PERCENT = 40`, `HANDOFF_PERCENT = 60`, `HANDOFF_REQUEST_LIMIT = 2`, `WAKE_LIMIT_CHARS = 12_000`, `BODY_LIMIT_BYTES = 64 KiB`, `REPORT_LIMIT_BYTES = 256 KiB`, `TASK_EXCERPT_CHARS = 2_000`, `FAMILIAR_LESSON_LIMIT_BYTES = 64 KiB`.
- `apply` takes one `Call`, mutates the swarm aggregate, and returns `Step` with deterministic `Applied` output and `Effects`.

### machines (src/machines/)

- Each module owns one state machine: its states, its legal moves, and the decision for the next move.
- `Transition` (`src/machines/mod.rs`) records one committed move (`machine`, `subject_id`, `from`, `event`, `to`) for Insula's transition log.
- Time arrives as input. No module reads a clock.
- The contract for each machine is in `docs/state-machines/`.

#### hallway_knock (src/machines/hallway_knock.rs)

- Owns the six SQL statuses of one Hallway Knock: `pending`, `claimed`, `started`, `completed`, `failed`, and `expired`.
- `knock_step` validates the legal transitions for `Claim`, `Settle(Started | Completed | Failed)`, and `Expire` before every store update.
- `knock_transition` builds the `Transition` record (`machine = "hallway_knock"`) for each allowed move.

#### knock_turn (src/machines/knock_turn.rs)

- The adapter doorman reports its flags, its elapsed times, and the time left until the knock expires.
- A knock that is not delivered gets the plan "deliver".
- Three timers fail a stalled step: start settle at 25 s, turn start at 60 s, and completion settle at 25 s.
- A turn that started and did not end fails when the knock expires.
- An ended turn that waits for its settle never fails on expiry.
- Without a failure, the plan names the settlements in order: `started`, then `completed`.
