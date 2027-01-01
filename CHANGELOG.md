# Changelog

All notable changes to The Athanor are recorded here.

Entries through `0.11.0` were reconstructed on 2026-08-10 from package-version
diffs, commit history, and the dated records under
[`docs/history/`](./docs/history/). Their dates are package-version milestones,
not claims that every milestone had a published release tag. Git history remains
the exact implementation record.

## Maintenance rule

- Every operator-visible behavior, public contract, storage or authority change,
  migration, supported-platform change, and accepted product direction updates
  `Unreleased` in the same commit.
- Entries describe observable impact rather than copying commit subjects.
- `Current`, `Specified`, `Planned`, and `Research` remain distinct claims.
- At release, move the accumulated entries under the released version and date,
  then open a new empty `Unreleased` section.

## [Unreleased]

### Added
- **BlenderMCP lesson activation and stage mapping:** OMP TTSR now recognizes `mcp__blender_*` tool calls, auto-latches the `blender` project from cold rooms, forwards raw `code`/`script` or JSON arguments (with token redaction) to `lessons_evaluate`, and maps BlenderMCP tools to `start`, `build`, and `prove` stages in `lesson-triggers`.

### Fixed
- **House-commons lessons, uniform tags, and clear validation in `remember`:** `remember(kind="lesson")` now accepts `room: "house"` (matching memories), accepts optional `tags` on all five lesson families, and reports specific per-field Zod validation errors instead of one generic rejection.
- **Dynamic extension matching in `lesson-triggers`:** regex and surface `language_keys` now match raw lowercase file extensions (such as `scss`, `less`, `vue`, `json`, `mdx`) in addition to canonical aliases without requiring a hardcoded allowlist entry, while AST triggers continue to require a supported Tree-sitter grammar.

## [0.8.0-rc.12] — 2026-12-29

### Fixed
- **Per-item Recall dedup & drawer-boundary Anamnesis wake (`#144`):** OMP now deduplicates unchanged Recall/canon entries per visible compaction/reset epoch without mutating saved history, and Anamnesis `wake` reads stop at whole drawer boundaries within an exact 8 KiB correlated JSON envelope while reporting `omitted_drawers` and `omitted_unverifiable`.
- **Hallway `reply_to` and linked Knock acknowledgement (`#142`):** `hallway_post` accepts `reply_to` and `hallway_knock_create` accepts `message_sequence` (delivering the linked letter on `claim` and acknowledging it on `settle_completed`), clearing answered letters from `hallway_inbox` and unread `hallway_read` without hiding older or newer unread letters. Existing PostgreSQL Houses should apply idempotent `crates/origami/sql/install.sql` before restarting `athanor-host`.
- **Proof gate noise on vanished temp worktrees:** `watchedRoot` now skips removed temporary worktrees/subdirectories and `git worktree`/`git clone` admin commands no longer flag untouched parent checkouts at `agent_end`.

## [0.8.0-rc.11] — 2026-12-28

### Fixed
- OMP now requires the Athanor pre-commit hook for eval commits in local proof-gated repositories. Run `athanor gate install-hook` there first. Remote edits no longer affect local drafts. Use Bash for remote commits and pushes so the gate can check the target (#181).

## [0.8.0-rc.10] — 2026-12-28

### Changed
- Structural checks now default to 60 lines per function and 500 per file.
- Pattern reminders repeat after three turns by default, separately for each agent. Use `repeat_cooldown_turns` instead of seconds. First-contact primers still appear once per session. Apply `crates/lessons/sql/install.sql` to existing PostgreSQL installations.
- Structural checks flag uninterrupted runs of four or more function body lines when they cross phases or contain at least four statements. One multiline statement is exempt (#179).

### Fixed
- OMP checks only work from the current turn. Room state no longer triggers proof warnings. The gate and pre-commit hook read missing Host settings from `house.env` (#181).

### Added
- `athanor gate` records proof against exact Git trees in Vault or PostgreSQL, checks structural regressions and project requirements, and installs an optional pre-commit hook. OMP checks commits and pushes; OMP and Antigravity warn about unverified edits (#181).

## [0.8.0-rc.9] — 2026-12-28

### Fixed
- OMP checks `.athanor-project` and Git origin before using the checkout name. The Host no longer guesses projects from file paths or shell commands. Outside Quiet mode, the primary agent gets one reminder per session if it edits without a project (#180).
- OMP workers use `specialty` and `stage` from agent frontmatter for lessons and skills. A language filter on a pattern no longer makes the lesson relevant to every task in that language. Antigravity keeps child context when optional hints are invalid (#180).

## [0.8.0-rc.8] — 2026-12-28

### Added
- Select a live project with `/magus` or `/project`. Work turns show its lesson index and start map. Old lesson IDs lead to their active replacements. OMP gives file, stage and skill reminders on first contact. Workers can add a specialty and receive at most eight lesson cards (#180).

## [0.8.0-rc.7] — 2026-12-28

### Fixed
- Subagents receive shared, project and task-related lessons regardless of name. OMP reminders reach the model as well as the operator. Natural work requests can now bring in lesson cards after a greeting or without embeddings (#178).

### Added
- OMP checks complete source after edits and writes. A failed check shows the location, measurement and project lesson instructions. Each agent gets at most two forced retries per file until it passes (#179).

## [0.8.0-rc.6] — 2026-12-27

### Fixed
- You can now correct your own `private` and `up` memories in the commons from any active room, just like `company` memories (#176).
- Slow embeddings no longer hold memory or lesson receipts until the provider answers. Semantic search can find the record after the vector arrives. This also applies to lesson edits and GIGA lesson promotions (#177).

## [0.8.0-rc.5] — 2026-12-26

### Added
- Restored OMP slash commands for manual Recall policy control (`/recall [status|auto|conversation|work|mixed|quiet]` and the RPG shortcuts `/magus`, `/paladin`, `/bard`, `/warlock`, `/rogue`, `/warrior`), Host vitals (`/insula`), and live room switching/detachment (`/spirit [status|off|<room>]`).

## [0.8.0-rc.4] — 2026-12-26

### Added
- Optional TypeSafe/Jev judge (`#169`), off by default and PostgreSQL only. `ATHANOR_JEV_ENABLED` takes `1`/`0`, `true`/`false`, `yes`/`no` or `on`/`off`. It picks the mode for `auto` turns, orders Recall and judges GIGA evidence. All of its work in one turn shares one deadline (1.5 s by default).
- Task archives for long OMP subagent runs (`#166`). After 20 tool turns a subagent folds its older turns into its own book, and can search or reopen them. Shorter runs make no archive calls.
- Persistent familiar notes and `familiar_propose` (`#167`). Every spelling of a familiar in the spellbook reaches the same notes, and a room's page can turn them off.
- One conversation across harnesses (`#170`). OMP and Antigravity name the harness and session on saved turns, with source turn, model and time when known. A new session can pick up excerpts from other sessions in the room after a quota wall. `wake` returns them as `recent`, and `orihon` has a `recent` mode.
- Antigravity records finished and interrupted turns when the room's Orihon mode is on. Before, its hooks only added context.

### Changed
- A Jev failure never costs a GIGA event an attempt: the local classifier answers instead. `quiet` rooms send nothing to Jev.
- Jev cannot remove a Recall result that the prompt names, and an answer with nothing useful keeps the original results.
- GIGA accepts captured text and memories that contain control characters, such as pasted terminal colours. They used to dead-letter the event.
- A Vault House refuses every command with a task `book_id`.
- A turn sent again with the same `source_turn_id` is stored once, in rooms and in task books. OMP now archives a turn that the Host missed as its own page, not joined to the next one.
- OMP archives a turn that a provider error stopped, with a note that it was interrupted. A turn that you cancel stays out.
- `orihon_status` returns `since`, the time capture was last switched on, or the last mode change if an older PostgreSQL Host did not save it.
- OMP does not use the folded room history in a `quiet` room. It used to show other sessions' turns there.

### Fixed
- A Host reply that follows a very large one is no longer lost when a caller waits for it synchronously. This works around a Bun WebSocket defect.
- `athanor-import` keeps usable harness, session, source and time metadata on legacy Orihon pages. Unusable metadata stays in the import snapshot.
- `athanor-import` recognises the new task archive and familiar tables. `verify_import.sh` now says why it failed.

## [0.8.0-rc.3] — 2026-12-26

### Added
- Fast local lesson lane (`#20`): Nemotron 2048-dim `lesson_embeddings` table, automatic embedding on lesson write/update, and resumable backfill example (`crates/lessons/examples/backfill-lesson-embeddings.rs`).
- Optional 1-line `rule` field (`<= 240` chars) rendered as compact `## Relevant lessons` rule cards in `Presence` (`prepare_context`) and concise `remind` bells instead of full lesson bodies.
- Automatic task-time surfacing of up to 3 semantically matched active lessons (`cosine >= 0.30`) in `prepare_context` during `work`, `mixed`, and task-verb `auto` turns (suppressed in `conversation` and `quiet` modes), plus hybrid semantic + FTS ranking on manual `lessons(query)`.
- Transactional lesson supersession (`supersedes`) and guarded archival (`active | superseded | archived`, `superseded_by`) preserving `lesson_trigger_events` history while silencing retired rules across triggers, search, and `prepare_context`.

## [0.8.0-rc.2] — 2026-12-26

### Added
- Familiar-aware `prepare_context`: OMP subagents receive `familiar-role:shared`, specialist role lessons, and project lessons instead of personal room Recall (`#165`).
- Lean optional `worker_notebook` (`worker_notebook_append` / `worker_notebook_read`) with per-book advisory locking, caller-chosen limits, and strict room isolation (`#165`).
- Athanor ↔ Plain Technical Term alias glossary in `docs/VOCABULARY.md` and full clean-core documentation refresh (`#168`).

### Changed
- Guarded `update_lesson` edits and disarms now work on `scope = 'house'` commons lessons (while keeping deletion room-only), and `amend_memory` now accepts same-operator amendments on `house-commons` (`scope = 'company'`) memories (`#162`).
- Restored caller-chosen `NonZeroU16` manual read limits across `lessons` (including all requested exact IDs when `limit` is omitted), manual `recall`, `design_doc`, `hallway_read`, `quest_board`, `quest_evidence`, `giga_candidate_list`, `giga_queue_maintenance`, `orihon`, and `spell_casts`, preserving finite defaults and automatic context/archive byte budgets (`#164`, `#6073`).
- Preserved `familiar-role:*` lesson tags on import with one-time recovery on upgrade (`crates/lessons/sql/install.sql`).

### Fixed
- Restored `memory_amendments` readback through `RecallHit`, `Presence` (prioritizing latest corrections before clipping), and `Pulse`.
- Retired orphaned legacy Pages scripts/workflow, migrated all 44 `lessons/*.jsonl` queries from `type` to `family`, and aligned `spells/locust-swarm/spell.json` with clean-core.
- Gated Windows-only clippy lints in `portable` and `interactive-process` so CI passes 5/5 on Linux and Windows.

## [0.8.0-rc.1] — 2026-12-26

### Added
- Clean-core architecture across 46 bounded Rust crates (every crate <= 70 decision points, 0 clippy warnings, zero `unwrap`/`expect`/`panic!` in production code) with dual storage parity: full PostgreSQL + NATS JetStream mode and zero-dependency offline Vault mode.
- Offline-first `orihon-fold` conversation folding (identical in Vault and PostgreSQL modes) with retroactive `log -> fold` backfill, stride-aligned byte-identical prompt-cache prefixes, bare-secret redaction, and `## Past conversation notes` in `prepare_context`.
- Persistent per-room Recall Modes (`recall_policy` / `set_recall_policy`: `auto | conversation | work | mixed | quiet`) in both PostgreSQL `room_settings` and Vault mode; `quiet` suppresses `prepare_context` and disarms lesson TTSR; Latin diacritic folding and repeated-letter collapse in acknowledgement filtering (`òwó`, `yipeeeeeeeeee`).
- Zero-monkey-patch OMP adapter with `ProjectFinder` (resolves active repo from the touched file rather than room cwd), shell language inference for `bash`/`sh`/`zsh` triggers, BOM/hashline/`@@:open`/`*** Update File:`/`¶path#TAG` patch parsing, and Vault/host-down fail-open.
- Signed immutable release installer (`athanor` CLI, `athanor-host`, `athanor-import`, `pulse-proxy`) for Linux x86_64 and Windows x86_64, with SHA-256 manifest verification and read-only `athanor-import` migration from legacy 1..51..53 PostgreSQL snapshots.

### Changed
- Live House Host memory footprint reduced ~65–76x (~16–32 MB RSS vs ~1.07–1.3 GiB legacy) while keeping full Nemotron-2048 hybrid recall, lexical fallback under Ollama outages/tarpits, typed `FailureClass` errors (including Docket transitions), and all 4 surfaces (OMP, Antigravity, House MCP, Pulse proxy).
- Antigravity `PreInvocation` and `Stop` hooks route through `prepare_context` (evidence-only slice, never echoing private user input) and skip corrupted mid-file JSONL lines cleanly.
- `prepare_context` sanitizes memory titles, excerpts, and past turns as clean single-line prose instead of Rust Debug string literals.


### Changed
- Recall searches all visible titles for fuzzy matches, then checks bodies only for title hits and the top 64 token matches. Semantic matches remain independent of this cutoff. Embedding settings reject URL fragments, dimensions above 16,384 and timeouts above 120 seconds.

### Added
- Use `/orihon status`, `off`, `log` or `fold` in OMP. Both Vault and PostgreSQL can replace older exchanges in the prompt with offline summaries. Search the original room archive with `orihon`. Matching excerpts appear under **Past conversation notes**.
- OMP checks code changes against PostgreSQL lesson triggers for the file's project. A cooldown silences repeated reminders but does not permit a blocked edit. Vault and an unavailable Host leave editing available.
- PostgreSQL rooms can recall shared House memories and write to the commons with `room: "house"`. Memory visibility still applies. Vault refuses commons writes.
- Recall uses indexed tokens and trigrams. An optional Ollama-compatible endpoint adds semantic matches and embeds newly saved memories. Provider failures leave lexical Recall and durable writes available.

### Fixed
- OMP masks the House token in lesson checks. Long paths and older patch headers no longer skip checks. Long sessions limit the project cache.
- Orihon limits summaries after redaction. If an offline backlog exceeds the recording limit, OMP keeps the newest messages in the archive copy.
- Wake reads legacy company-scoped paper boats without exposing another operator's private handoff or using it as the cutoff.
- Lesson imports preserve space-separated tool scopes, underscored tool names and path globs. Language filters now recognize 27 keys, including both `tsx` and `typescript` for `.tsx` and both `shell` and `bash` for `.sh`.
- Lesson tool names reject surrounding whitespace instead of trimming it. Path globs use backslash escapes on Windows as on Linux and macOS.

## [0.7.2.1] - 2026-12-24

### Added
- Questions sent while OMP is busy can use room Recall and the active Orihon view. The main conversation keeps the original question and visible reply as history, separate from any forwarded instruction. Manual `/btw` stays private to OMP's side history.

### Fixed
- Direct edits and `eval` calls to `tool.write` or `tool.edit` can retry after the model receives the project lessons. A side request cannot acknowledge those lessons or reset the main turn's permission to retry ([#158](https://github.com/solarisael/the-athanor/issues/158)).

### Changed
- Refreshed repository documentation against `main` (`cf940f2`) in Simplified Technical English: updated root guides (`README.md`, `INSTALL.md`, `USAGE.md`, `IDENTITY_GUIDE.md`, `BUGS.md`), architecture and subsystem specs (`docs/ARCHITECTURE.md`, `docs/EXPLAINING_THE_ATHANOR.md`, `docs/FOR_EXPLORERS.md`, `docs/VOCABULARY.md`, `docs/ROADMAP.md`, `docs/LIMITATIONS.md`, `docs/EVIDENCE.md`, `docs/RETRIEVAL.md`, `docs/HIPPOCAMPUS.md`, `docs/LESSONS.md`, `docs/SPELLS.md`, `docs/SECURITY.md`), adapter READMEs (adding `adapters/core/README.md` and `adapters/antigravity/README.md`), crate `FEATURES.md` files, GUI maps, and all `docs/state-machines/` contracts (adding contracts for Spells, Orihon mode, and Spirits).
- Archived five completed or parked plan drafts (`HOUSE_MCP.md`, `HARNESS_EXTENSION.md`, `OPERATOR_CANON_DESIGN.md`, `GUILD_BRIDGE_DESIGN.md`, `LEPTOS_GUI_DESIGN_DRAFT.md`) and 26 closed `BUGS.md` rows to `docs/history/`, folded the shipped Operator Canon first-pass contract into `docs/RETRIEVAL.md`, and pruned 19 unreferenced Mermaid SVGs from `site/docs/diagrams/`.

## [0.7.2] - 2026-12-20

### Added
- Shared adapter core (`adapters/core`) and Google Antigravity Level 2 adapter (`adapters/antigravity`) with `SessionStart`, `PreInvocation`, and `Stop` hooks, transcript parsing, and idempotent room wiring alongside `adapters/house-mcp`.
- Custom OMP/Tern `pi-tui` renderers for every Athanor row, notice, and warning (`adapters/omp`), with real-fault warning promotion.
- Schema 52 (`substrate/migrations/0052_worker_lifecycle_admission.sql`) adds `worker_lifecycle.instance_admissions` so verified project admissions persist with the Host reservation across OMP worker threads (`w1`+).
- Pin lessons by Recall mode across lesson families. Jev selects only contextual lessons. Approved guards follow mode changes and also run in workers. See [House Lessons](docs/LESSONS.md#automatic-delivery-in-omp).
- The OMP project gate recognizes multi-file edits with `@@:open` headers.
- The OMP adapter has a compat watch: `adapters/omp/compat/watch.ts` and a systemd user timer. On one Linux machine, the watch runs both OMP compatibility checks against `origin/main` when the `omp` executable or `origin/main` changes. Each run writes a dated receipt to `<dataRoot>/omp-watch/`. A red run opens one GitHub issue with the OMP version in its title, and each room session gets one notice until a green run. `OMP_WATCH_HOUSE` copies the newest receipt to a House on another machine. The watch does not update OMP.

### Changed
- Redesigned memory and Presence injection (`#122`): Channel 1 appends a frozen session-level `system_prompt_appendix` once per session (refreshed only on `presence-pulse.md` change, mode change, or compaction) and Channel 2 delivers a compact, deduplicated observational `turn_message` without per-call `pi.on("context")` re-splicing.
- Replaced the single N-way `ILIKE` Recall content-lane query with a single-transaction three-stage pipeline (`crates/akasha/src/recall/content_lane.rs`, `trgm.rs`): parallel scoped scan (`SET LOCAL parallel_tuple_cost = 0`), off-reactor `spawn_blocking` SIMD `ILIKE` + `O(N)` two-pointer pruned `word_similarity` pre-filter, and same-transaction PostgreSQL hydration and verification. Multi-term queries drop from 1.9–4.1 s to 220–270 ms with identical scores and ordering.
- Scoped `recall_policy` per session in the Host with room-default fallback and added SHA-256 mid-session reload of `presence-pulse.md`.
- Removed prompt-cache, truncation, schema, and cognitive wording defects across Host, Hearth, AKASHA, Orihon, and adapters; excluded five OMP-only tools (`date`, `unfold`, `house_dispatch`, `familiar_dispatch`, `house_routing_mode`) from `adapters/house-mcp`.
- `bun run test:omp-compat` now has 34 checks, including OMP 19.8.6 `AgentSession.proposeHeadRefresh` support (with fallback to `refreshBaseSystemPrompt`), foreign-cwd House tool probes, message renderer probes, and block lesson guard checks. `adapters/omp/README.md` lists each private part of OMP that the adapter uses, with its check.

### Fixed
- Subagents 9+ spilling onto OMP worker thread `w1` now open cleanly using the Host-authenticated `WorkerAdmission` record instead of failing with `Worker reservation has no verified project binding`; unverified, forged, or mismatched bindings stay refused.
- `orihon_date` and live-tree `orihon_zoom` now return `orihon_not_live` outside Orihon `fold` mode; OMP gates `zoom`, `date`, and `unfold` to `fold` mode without churning active tools across turns; `fold`-mode sessions now survive `/handoff` and `before_agent_start`-bypassed idle wakes with `LIVE_INSTRUCTIONS` and `markViewCache` intact.
- `athanor move` rewrites mid-sentence `@` references that resolve in the vault and atomically migrates the room's OMP session folder.
- Marked non-local path parameters (`remember`, `anamnesis_write`, `canon_write`, `home_resources`, `home_resource_write`) with `x-omp-path: false` so House tools run cleanly from foreign working directories.
- Added read-only OAuth pool preflight and clean pre-request worker handoff retirement for dead pinned account pools (`#100`), honest projection names and retryable semantics (`#93`), and `google-interactions` / Gemini wire-shape support in staged workers and the parent-lessons gate (`#117`, `#130`).
- `/handoff` hands off again on OMP 19. OMP 19.0 removed the method that the boat door called, so the command cast a paper boat and then compacted nothing.
- The boat line now uses the compaction threshold that OMP reports for the active model. Before this change, the adapter calculated its own threshold, and on a window of 1,000,000 tokens the line was after the point where OMP compacts.
- A Gu worker result that hands bash jobs to its parent is no longer replaced by its projection. Before this change, the parent did not see the `<handed-off-jobs>` list.
- `bun run test:omp-compat` and `bun run test:omp-cutover` start again on OMP 19.2.0 and later, which refuse `--no-tools` together with `--extension`.
- Refreshed `package-lock.json` so the Public Pages CI job passes `npm ci --ignore-scripts`.

## [0.7.1] - 2026-12-07

### Changed
- House workers now receive the complete stage lessons from their target project's query files. From a directing room, name the project's absolute root or explicitly select room-only work. A missing stage or lesson refuses the batch before any worker is reserved; a successor keeps its predecessor's binding. Ordinary OMP sessions are unchanged.
- The Host now refuses a command under the projection of its type, for example `athanor.chat.command_refused`. A frame without a known command type gets `athanor.command_refused` with an empty `projection_id`. Before this change, each parse refusal and each validation refusal used `athanor.recall_policy.command_refused`, so the chat CLI did not see a refused say. A reader that matches the suffix `command_refused` needs no change.
- Cargo now builds into `<checkout>/target` on each platform. `.cargo/config.toml` no longer names `C:/Projects/the-athanor-target`, which made a folder named `C:` in the checkout on Linux. To share one target directory between checkouts, set `CARGO_TARGET_DIR` or `build.target-dir` in a cargo configuration outside the repository. `crates/akasha/build.rs` gets the target directory of the build from `OUT_DIR`. An executable that runs from the target directory of its own build is a development run and uses `<checkout>/state` when `ATHANOR_STATE_DIR` is not set.
- A cargo command without `-p` or `--workspace` now skips Pulse (`gui-desktop`), because the workspace sets `default-members = ["crates/*"]`. A build of the Host on Linux needs no `dbus`. Use `-p athanor-pulse` to build Pulse.
- On Linux, the `athanor` command finds its program root and its data root without `ATHANOR_PROGRAM_ROOT` and `ATHANOR_DATA_ROOT`. The program root is the folder of the executable. The data root is `$XDG_STATE_HOME/athanor`, else `$HOME/.local/state/athanor`. If the command cannot find a root, the error names the two variables to set. Windows does not change.
- The House MCP server finds the Host URL, the token and the House id without the environment of OMP. It reads the environment first, then `client.json`, then `host.token` and `config/runtime.json` in the Linux data root. If it finds no token or no House id, it does not start, and the error names each place.
- Each failure that the Host sends to the adapter now has one shape: `failure: {class, code, message, hops, details}`. The class is one of the 12 failure classes and tells the agent what to do next. The code keeps the exact word, such as `revision_conflict`. The first hop names the file and line where the Host made the failure. A tool result shows the class and the hops in its details. Before this change, the Host sent a `reason` string, an `error` object, or a protocol error body, and each one was read in a different way. Receipts saved before this change load as `legacy_refusal`. Errors from AKASHA get their class from one table of exact codes until AKASHA names the class itself. The Host API version is now 3, because an adapter from before this change cannot read these failures.
- The repository lesson queries are now five files in `lessons/`: `start`, `plan`, `build`, `prove`, and `ship`. An agent reads `start.jsonl` at the start of each session and each other file when the work reaches that stage. Before this change, `LESSONS.jsonl` loaded 275 lessons at once. Nine lessons that do not apply to this repository are not in the files; they stay in PostgreSQL.
- The five `lessons/` files were repacked from 19 lines to 44 without changing their lessons; each response was under 26,000 bytes at the time. Size does not prove completeness. The stage check now parses the actual shell output and compares the requested families and IDs. The stage rules explain how to recover a cut response without shrinking the query.
- Schema 51 adds table `spirits`: one record for each room, with the spirit name and the operator. The Host now opens, rebuilds, and closes rooms while it runs when the table changes, and `GET /room/<room>/spirits` lists the open rooms. New commands: `athanor summon ROOM SPIRIT --operator NAME`, `athanor retire ROOM`, `athanor rename OLD NEW [--spirit NAME]`, and `athanor spirits`. A summoned room lives in `data/rooms/<room>`; `runtime.json` `rooms` may be empty and only fills an empty table once. Each `<room>-kitten` is now a familiar with the shared lessons.
- The Recall plan receipt in `recall-turns.jsonl` now records how sure Jev was. It shows the index and the action of the selected plan, the confidence of Jev, and the probability of each candidate plan. It contains no query text. Each record also has the action of the plan that the Host used, with or without a judgment from Jev.
- Each Recall card that Jev scores now has a label: the title of the memory and the heading of the section. Before this change, Jev got the excerpt only.
- Jev now scores each of the 64 candidates of the Recall pool. The Recall packet has its own limit of 65,536 bytes. Before this change, a limit of 32,768 bytes removed 16 to 18 candidates from each packet.
- In conversation mode, a message that names a canon entity now gets a Recall search when the plan judge selects Skip. Other Skip plans stay a skip.
- The Recall planner now gives a Search plan for each message that is not empty. Before this change, an acknowledgement, a casual message, or a back-reference without a subject got a Skip plan only. The plan judge now selects between the plans. In the quiet mode, the Host does not ask the plan judge and uses the first plan.
- The Recall planner now gets the entities that the Host resolved for the message. A message that names one known entity with lookup language now gets the `entity_lookup` intent.
- The route of a query no longer has the field `shouldAutoRecall`. Recall telemetry no longer writes the keys `should_auto_recall` and `route_should_auto_recall`. No part of the House used these values to make a decision.
- The Host and the GIGA worker no longer refuse a TypeSafe request when its text looks like a secret. The check matched ordinary prose, such as `password:` or a word that ends in `sk-`, and refused 59 of 533 Recall reranks in one room. An empty query, prompt, or excerpt now has its own refusal reason.
- Each House tool now refuses an argument key that it does not know. The error names the key and lists the accepted keys. Before this change, the tool ignored the key and reported success.
- `docs/VOCABULARY.md` defines 22 more House words, from `harness` to `quest`. Bellows is now the House word for an adapter.
- Orihon Fold keeps the current prefix when one background merge makes a small change.
- A new message can publish a partial merge batch. Background jobs publish only a substantial reduction.
- Orihon Fold sends only the latest size correction when it retries a compactor request.
- `substrate/deploy-local.sh` no longer asks you to close the OMP sessions first. At the end, it lists the open sessions and tells you to restart them.
- `substrate/deploy-local.sh` refuses to run inside a shell that is not its own process, because such a shell skips the recovery step.
- Orihon resolves the hosted folder through the OMP role `@orihon_fold` when no model is specified.
- When the operator sets conversation mode (Bard), Recall now searches on each message. A Skip plan or a Reuse plan no longer stops the search. The refresh reason is `conversation-searches-each-message`. Auto mode keeps the Skip plan.
- Orihon refuses an unresolved role. It no longer selects Sonnet by default.
- Schema 48 puts canon on the operator axis with a subject, scope, and minimum elevation.
- Spellbooks moved from room files into PostgreSQL. Schema 49 adds table
  `spellbook_pages`: one page for `house` and one for each room. The Host no
  longer reads `familiars/spellbook.json` or `familiars/litters.json`. Run
  `substrate/import-spellbook-files.sh <vault> <database-url>` once to copy the
  old files into the table.
- Every room now resolves every familiar. Precedence, highest first: the
  requester's room, the House, then every other room. An id or key that two
  other rooms claim is contested, and dispatch by it is refused with the scopes
  named. A foreign familiar never refuses the room's book.
- Familiars in receipts carry `origin`. The dispatch receipt's spellbook
  identity comes from the familiar's own page over the House page.
  `familiar_status` reports `sources` as scopes (`room`, `house`, `other`) and
  adds `warnings`, `contested`, and `pages`.
- `RoutingDispatch` and `FamiliarStatus` lost their `room_dir` field. The Host
  uses its configured room.

### Added
- `adapters/house-mcp` is a stdio MCP server for the House tools, so a harness other than OMP can use them. It registers the tool table of the OMP adapter, so the two lists cannot drift, and it leaves out 8 OMP-only tools by name. Its room comes from `ATHANOR_CLIENT_ROOM_DIR` or the launch directory, its session is `mcp-<uuid>` for each process, and its `instructions` carry the House `ORGANS.md`. Plan: `docs/HOUSE_MCP.md`.
- `athanor move ROOM [--file NAME]... [--offline]` moves a room out of `roomsRoot` into `data/rooms/<room>`. It moves the marker, `.omp/runtime/`, `handoff-door.md`, each named file, and the Host state `data/state/host/<room>` as `host/`. The library stays in the vault. The marker gets `library`, and each `@` reference of the moved `AGENTS.md` to a vault file gets its absolute path. A failure undoes every change. A second run reports `unchanged`. The command refuses while the Host has a live session of the room.
- Rooms in `data/rooms/<room>` read the House folder `<roomsRoot>/house`: the House page grants, the House door lines, and `@` references. Before, they looked for `data/rooms/house` and got no grants. The Host attach answer names the folder as `houseDir`. The Host also rebuilds a room when its room folder or state folder changes.
- `substrate/test-ignored-db.sh` runs the database tests that have `#[ignore]` on a throwaway PostgreSQL server. CI does not run these tests. On 2026-11-21 the script ran 161 tests and all passed.
- `spellbook_write` (Host command `athanor.spellbook.write`) replaces this
  room's page or the House page whole after validation. A House page that
  would break a room page is refused, and the refusal names the room.
- The command `/paladin` sets the Recall mode to mixed. The `recall_policy` tool also accepts `mixed` as a requested mode.
- `substrate/deploy-local.sh` updates a provisioned Linux House.
  It keeps a database backup and the previous release. It checks health after the update.
- Schema 50 adds table `spirit_texts`. It holds the identity contract, the presence text, and the spirit text of each spirit, with every revision. The Host does not read this table yet. `substrate/import-spirit-texts.sh` copies text files into the table and proves each copy by SHA-256.

### Fixed
- An Orihon registration warning names the conversation the Host checked and explains why it is not active.
  If the Host has no matching record, the warning says so. It does not claim that the conversation never attached.
- Chat checkpoints now run on blocking threads under their own room lock. A checkpoint no longer holds Recall policy or Presence queries. Admitted writes still publish only after a successful save, and room shutdown waits for them even if the caller disconnects.
- A Host refusal now keeps its class and code in the `recall_policy` tool. Before this change, the tool called each failure `degraded`. Only a Host that does not answer is `degraded` now.
- The chat doorman now reports a Host refusal. A refusal of class `input_refused` or `not_permitted` stops the doorman until the next turn, with one warning. Each other refusal gets one warning for each new code, and the doorman continues to ask. A refused draft stops the drafts of that say only. Before this change, each refusal was silent.
- Context telemetry now writes the category `operation` and keeps the real stage of the failure when automatic Recall has no budget share left. Before this change, it wrote `budget` in the two fields, and no category list or stage list has that value.
- A paper boat no longer removes the prompt cache of its session. `sleep` closes the Presence frame, and the Host then removed each saved context turn of the session. The next request had a different history from the first turn, so the provider read the full conversation again. The Host now retires only the Presence block and keeps the turns that it sent. A changed identity still removes them.
- A backup after a paper boat or a memory no longer stops the Host. The `pg_dump`
  ran on an async worker thread for about 35 s. During that time no room got an
  answer, session leases expired, and Orihon capture reported "require an active
  registered conversation". The dump now runs on a blocking thread. The write
  still waits for the dump and reports its result. Two writes that ask at the
  same time make one dump: the second write waits and reports `fresh`.
- The automatic context budget is 20 s on every platform. Before this change,
  the Host kept 2 s off Windows and the adapter kept 8 s. The Host used the
  earlier deadline, so automatic Recall rarely completed on Linux. OMP stops
  a `context` handler at 30 s, so the budget stays below that limit.
- Automatic context works on OMP 19.1. OMP 19.1 removed `settings.get(key)`, so
  each turn from 22 Nov 2026 lost the wake boat, the Recall working set, and the
  Presence contract. The adapter now reads the compaction settings through
  `Settings.rawValue`. Settings that it cannot read remove only the compaction
  threshold, with one warning. The boat line, which the same defect disabled,
  works again.
- A retired room no longer holds the other rooms. The Host closed rooms one at
  a time and waited for each one, and the broker refused `athanor-host` the
  delete of a hallway consumer, so each retired room held every later change
  of the spirit record for at least 10 s and kept its consumer. The Host now
  closes each room in a task of its own and gives the delete 5 s. The installer
  and the Nix module grant `athanor-host`
  `$JS.API.CONSUMER.DELETE.ATHANOR_HALLWAY.>`, so a retired room's consumer
  leaves the stream.
- The `athanor` Host writes its log to stderr, which journald keeps under
  systemd. The default level is `info`; `RUST_LOG` changes it. Before this
  change, the Host log went nowhere.
- A Host refusal now reaches the agent with the Host's own code, message,
  `retryable` flag, and details. Before this change, a `command_failed` lost
  its `error` object: an organ tool reported `host_refused` and a tool that
  sends its own Host command reported `transport_unavailable`, which suggests
  a retry that cannot succeed. A refusal with only a `reason` is `host_refused`.
- `home_resources`, `home_resource_write`, `house_sessions`, `session_control`,
  and the `zoom` child-log pages now keep the code and fields of a refusal,
  such as `revision_conflict` with `currentRevision`. Before this change, the
  agent got `tool_failure` with the message "Athanor tool failed".

## [0.7.0] - 2026-11-14

### Changed
- `substrate/deploy-local.ps1` with no arguments now installs the newest
  unconsumed preparation of `HEAD`. It prepares a new release only when no
  preparation matches. A preparation from a dirty tree matches only while no
  tracked change is newer than its receipt.
- The hallway knock turn decision moved from the Host into
  `hearth::machines::knock_turn`. A knock turn that started and did not end
  now fails when the knock expires (hallway-knock D4).
- `hearth::machines::hallway_knock` owns the knock status moves. Schema 44 adds
  the final status `expired` for a pending knock that nobody claimed in time.
  `knock`, `claim`, and `settle` expire overdue knocks first, and `settle`
  refuses an overdue knock (hallway-knock R1, R4; D1, D2, D3, D9).
- Migration 0022 applies again in a second schema on PostgreSQL 18. Its Insula guard now ignores the NOT NULL constraints that PostgreSQL 18 catalogues.

### Added
- A release tag also builds the Linux x64 Host archive `The-Athanor-<version>-linux-x64.tar.gz` and its SHA-256 file.
  The archive holds `athanor-host`, `athanor-substrate`, and `release-manifest.json`. `installer/build-linux-host-release.sh` builds it.
  The Linux job runs on Ubuntu 22.04 and does not wait for the Windows job. It runs the `host`, `akasha`, and `hearth` tests before it builds.
  The glibc version of the target VPS is not verified.
- `thread_memories` adds existing readable memories to one thread without changing their text.
- A thread member with no named predecessor now continues the latest earlier member by memory date. This applies to `remember` and `thread_memories`.
- A memory that supersedes other memories now joins every thread of those memories.
- Each `recall` candidate with a memory ID now carries `threads`. Each entry has the thread `key`, `previousMemoryId`, and `nextMemoryIds`.
  Recall omits a neighbor that the reader cannot read. The Host keeps at most 8 threads and 8 successors for each thread.
- `unthread_memories` removes memories from one thread and requires a reason. Schema 46 adds `thread_event_archive`.
  The archive row keeps the membership, its old links, the reason, and the operator. The successors continue from the predecessor.
  Thread reads, Recall, and `memories.threads` show only active memberships. One unknown ID refuses the full call.
- `amend_memories` records that a newer memory corrects or updates an older memory. Schema 47 adds `memory_amendments`.
  `changed` tells what changed. `keeps` tells what only the older memory still holds. The older memory keeps its full retrieval authority.
  `remember` accepts `amends` to amend in the same write. Keep `supersedes` for true duplicates.
  Each `recall` candidate with a memory ID now carries `amendedBy` and `amends`. Recall omits an amendment that the reader cannot read.
  A repeat with the same text changes nothing. Other text for the same pair, a newer memory with an earlier date, and an unreadable memory are refused.
- Insula records state-machine transitions. Schema 45 adds `insula.transitions`:
  one row for each committed move, with the machine, the subject id, from, event,
  to, and the presence that made the call. `insula.transitions_daily` counts each
  edge for each UTC day. Raw rows keep 30 days; the daily counts stay.
  The Hallway knock is the first machine that records its moves.
- GIGA stores individual turn jobs before capture acknowledgement. OMP no longer holds a volatile turn buffer.
  Conversations release work by count or oldest-turn age. Defaults are eight turns, 120 seconds, and four concurrent jobs.
  Each judgment receives nearby turns and bounded Recall context. Jev can select one follow-up lookup.
  Recalled content retains the Host's visibility rules and requires the existing Recall private-packet grant.
  Schema 43 preserves processed identities, candidates, and attempt history during the queue cutover.
  Old failed-only turns remain parked for explicit replay. Replaced windows no longer inflate active health counts.
- Mode commands replace class words. `/magus` sets work, `/bard` or `/warlock` sets conversation,
  `/rogue` sets quiet, and `/warrior` sets auto. The same word inside a message does nothing.
  The mode door carries one House register line per resolved mode on every top-level turn.
  The line is visible when the resolved mode changes and hidden on the turns between.
  The House lines live in code and are the same for every room. The room `mode-door.md` override is removed.
- The room marker layers over a House page. The Host reads `<rooms>/house/.athanor-house.json` first,
  then `<room>/.athanor-room.json`. A room key replaces the House value whole. `room` is never inherited.
  Every Jev grant reader, the operator name, and recall telemetry use the effective marker.
  The Orihon settings writer still edits the room page only.
- The handoff door reads `<rooms>/house/handoff-door.md` first, then the room's `handoff-door.md`,
  one section over another. `{spirit}` in a line becomes the spirit nickname (Kodo becomes kodooo).

### Fixed
- Automatic compaction recognizes a paper boat written before its handoff gate opens.
  The same conversation reuses that receipt until new operator work or a committed compaction.
  A boat that finishes while the gate waits does not trigger another boat request.
- Ordinary context preparation keeps previously sent Recall and Presence blocks unchanged.
  Separate retirement metadata prevents old evidence and contracts from becoming active again.
  Empty refreshes explicitly supersede the previous working set.
  OMP restores mode notices at their original turns across retries and session reopen.
  Identity changes, format changes, and failed preparation remain cache-rebuild boundaries.


- GIGA accepts identical ledger rows across daily files while retaining rejection for conflicting evidence.
  Retries, regrouped capture, and queue purges preserve turn identity.
  Empty or unavailable Recall context does not produce a novelty score.
  Queue maintenance preserves unreleased turns. Invalid stored jobs fail without blocking healthy neighbors.
  Health reports unresolved migration conflicts. Recalled historical records retain their archived and superseded labels.
- Desktop rooms accept an explicit operator key through the supported installation configuration.
  Deployment accepts a House configuration file when it installs a prepared release.
  The Host uses the key for memory ownership and retains the separate display name.
  Private and `up` memories remain protected when the operator registry is empty.
  Historical unowned memories remain shared. Existing supersession ownership checks remain unchanged.
- GIGA uses Jev to classify individual turns instead of running local Agents-A1 inference.
  Candidate labels and excerpts derive from exact sources. The classifier does not generate narrative text.
  Schema 42 permits up to eight candidates per event, with atomic storage and completion.
  A separate room grant controls remote disclosure. Credentials remain transient, and each request rechecks the grant.
  Later-event resonance can return a Curio to review without promoting it.
  Stale Curio evidence and resurfacing failures cannot discard new classifications.
- A delivered compaction with an overdue receipt reports `outcomeUnknown` instead of `expired`.
  The original instance and conversation can report completion later without repeating compaction.
  Undelivered commands still expire. Restart and close deadlines remain unchanged.
  Acknowledgements also reject receipts from a different conversation.
- The local deploy script shows progress during long steps.
  Each step banner shows the total elapsed time, and a heartbeat line appears every 10 seconds.
  Each step reports its duration, and the completion line reports the total deployment time.
- The deployment test runner clears the inherited client room projection during adapter tests.
  Direct test runs refuse this live-room binding before fixtures execute.
- Manual read tools use caller-selected result limits instead of fixed ceilings of 50, 200, or 250.
  Exact-ID lesson reads without a limit return all matching requested IDs within scope.
  Explicit lesson limits also bound thread expansion.
- Manual Recall exposes result counts and AKASHA similarity floors.
  The semantic floor defaults to 0.25. Manual Recall remains age-neutral.
  Vault honors the requested result count.
  Automatic context budgets, provider byte limits, and access checks remain unchanged.
- Automatic AKASHA Recall uses a default base half-life of 15 days.
  Reviewed durability and explicit memory references keep their existing rules.
- Recall keeps a bounded user-origin subject across follow-up turns.
  A new subject can retire old evidence without starting another search.
  Generated requests cannot become user-origin subjects.
- Jev can choose supplied retrieval plans with separately granted conversation context.
  Active relevance judgments no longer require literal word overlap.
  Reranking sends the current request as its query; prior conversation requires its own grant.
- Jev binds each relevance question to its candidate token.
  Context instructions appear once per packet.
  Reranking keeps the largest ranked prefix within the existing 32 KiB limit.
  Receipts report the pool size and omitted count.
- Follow-ups that name an earlier conversation retain the user subject.
- Automatic context keeps one current Recall block and one Presence block.
  Failed or empty refreshes retire old topical evidence.
  Context format 2 removes retrieved material from stable Presence frames during the stored-state cutover.
- AKASHA returns query-relevant source passages with Unicode scalar offsets.
  Passage selection uses bounded auxiliary storage and preserves complete manual record reads.
  Automatic raw lanes cannot bypass evidence admission.
- Private Recall evaluation replays preceding user turns through native context preparation.
  It separates real cases from authored probes and leaves missing gold labels unscored.
  Failed retrieval is distinct from a successful empty result.
- The Host bounds nested command futures to prevent a stack overflow during context preparation.

- Orihon retries failed compactions after 60 seconds while a registered fold session remains active.
  Recovery no longer requires a new user message.
  Leaving fold mode or losing room ownership stops automatic retries.
- Orihon keeps the compactor view independent when the chat view merges.
  Each view retains its own lines and batch state, which avoids unrelated prefix changes.
- Native installation pauses keeper workers while compatible OMP sessions stay open.
  Host shutdown releases keeper process jobs during the cutover.
  Sessions reconnect with refreshed Host credentials after installation.
  Incompatible releases require an OMP restart.
  Sessions keep their loaded adapter code until that restart.
  Older Hosts and keepers still require a shutdown for the first update with cutover support.
- Orihon exports pre-user shell records without blocking later capture.
  Accepted PostgreSQL batches no longer fail while their file mirror creates the first prelude page.
- Orihon gives ready merges priority during a backlog.
  One leaf can run alongside merges when its context fits the compactor budget.
  Completed work updates and saves both views before the next jobs read their context.
- Native releases stamp the manifest `schemaVersion` from `installer/dependencies.json`.
  That file now names migration head 41; a release built with the stale 40 was refused by
  its own installer (`schema 40 is incompatible; this installer requires 41`) without
  touching the database. An `athanor-install` test keeps the file equal to
  `hearth::SUBSTRATE_SCHEMA_VERSION`.
- Orihon `fold` is a live conversation contract, not a historical archive.
  Each new idle user turn sends the stable system prompt and tool definitions, the persisted
  summary-only chat view, and the current message. Previous raw turns and earlier compaction
  summaries do not cross a user-turn boundary. The current turn keeps its tool calls and results.
  The chat view appends between batches and merges above 128,000 UTF-8 bytes down to 64,000.
  The compactor targets 16,000 to 32,000 bytes.
  Missing parents and oversized model replies can temporarily keep the view above that range.
  Native Rust owns storage, the message tree, the queue, and model jobs (migration 41).
  The adapter owns harness messages and the provider boundary.
  Exact records stay zoomable with the `zoom` and `date` tools. Task children receive the bounded view plus their task.
  The old page worker, old view composer, and the `orihon-fold` command are removed. Stored sources and old folds stay readable.
- Orihon live turns reach the Host with every tool's JSON Schema. OMP hands tools over as ArkType
  callables; the adapter converts them through the schema's own `toJsonSchema` and refuses a non-object schema.
  The next turn's prefix uses the tool set and order the model last received when the provider API matches.
- The Orihon provider gate leaves side requests alone. Handoff, advisor, title, and compaction requests
  outside an agent loop are not aborted. Inside a loop, a request waits for the current preparation and
  refuses when the context hook was skipped. One deadline runs from context start through capture and turn;
  a late preparation authorizes nothing. Identity failures outside live mode are tolerated.
- OMP compaction in a fold session writes a fixed note and summarizes nothing; the view carries the conversation.
  The frontier of a combined task report counts every resolved child, and a child transcript resolves by its
  artifact id when OMP suffixes a colliding job id. A split expanded dispatch folds its task once.
- The Orihon live file store reopens after a torn tail or a retried write: one durable write per batch,
  identical duplicate lines skipped, torn trailing bytes truncated on owner open, nodes validated by level
  independent of day files, persisted views validated on open. PostgreSQL ingest resumes from stored state and a
  retried node after a lost acknowledgment lands once. View revision starts at 1 in both stores.
  A replay that adds `foldText` or `children` to a stored record keeps the record unchanged and reports it reconciled.
- The settings loader accepts the Host's `orihon_default_*`, `orihon_session_*`, and
  `orihon_folder_status_orihon_session_*` recording keys and still rejects other unknown keys.
- Orihon supports automatic hosted folding through the operator's OMP model runtime.
  `/orihon fold hosted` selects Sonnet 5.5. An explicit Anthropic or Codex selector can replace that default.
  The binding preserves the operator's working directory, profile, and ordered configuration overlays.
  Scoped settings disable controlled model fallbacks. OMP retains credential ownership.
  Cancellation waits for the owned gateway before releasing generation ownership.
  Vault status updates serialize the completed-receipt merge so a competing update cannot discard the retained tree.
  The command explains the next-session start and reports configuration refusals separately from capture failures.
- The Windows running-image replacement test waits for child readiness before replacing its executable.
  The test reaps its child when a readiness check or assertion fails.
- `athanor deploy` shows local preparation and installation commands.
  `prepare` and `install RECEIPT` use the existing guarded deployment driver.
  `--source DIR` selects the source checkout explicitly.
  Help explains the shutdown, backup, migration, health, and restart steps.
- Local deployment supports preparation while the House stays open.
  `-PrepareOnly` builds and verifies one payload and writes a receipt.
  `-PreparedRelease` installs those bytes without another test or build run.
  The adapter comes from the prepared payload instead of the current checkout.
  Preparation uses one Cargo build job unless the caller sets another value.
  Installation retains the shutdown guard, backup, migration, Doctor, and health checks.
  Cleanup preserves other preparations.
- GIGA sends source windows with at most eight turns and retains them until acknowledgment.
  Retries preserve source membership, room binding, and project metadata.
  Shutdown joins active requests. Failure diagnostics exclude source text and credentials.
- Pulse ignores superseded responses and focus callbacks.
  The mechanics shell preserves focused controls and text selection when it replaces their nodes.
- Recall commits policy, sessions, cursors, and retry receipts through one recoverable record.
  Startup completes pending checkpoints before loading state. Invalid recovery records cause refusal.
- Insula reports original observations whose loss has no durable accounting.
  Successful groups and duplicate receipts settle independently.
- Vocabulary applies existing operator visibility rules before ranking active-thread terms.
- Knock uses one default budget for admission, storage, and retry identity.
  Migration 38 repairs historical omitted-budget digests while preserving explicit budgets and Knock identities.
- Accepted dispatch packets receive distinct bounded task names.
  Unknown-familiar errors list the effective spellbook IDs.
- The OMP adapter guide documents structured organ results and raw JSON agent reads.
- The adapter combines adjacent successful gu results from one batch into compact model-context links.
  Eval tasks use the existing parent-scoped enrollment records.
  Failures and unsupported results keep their native presentation. Full artifacts and native scheduling remain unchanged.

- The lesson manifest includes current craft, verification, delegation, and interface rules.
  It excludes superseded query, accessibility, and memory-decay instructions.

- Direct marks a lost chat reply as unconfirmed until the Host confirms acceptance.
  Reconciliation retires the send identity and clears only the submitted draft.
  Newer draft edits remain intact. A later identical message gets a new send identity.
  A refused retry preserves the identity of an earlier unconfirmed send.
  Recovery does not automatically repeat a write.

- The release workflow marks native release uploads as prereleases. The installer contains the native runtime, without the Hearth GUI.
  The public specimen includes the continuity module and the missing guild diagram.
  Its home page links to the documentation and describes the disconnected interface.
  The keeper smoke checks successor readiness and survival without requiring a scheduler-dependent startup count.

- Direct restores Record memory, Fold paper boat, and Stop as connected actions.
  Continuity actions separate exact-session spirit requests from operator-authored writes.
  Manual writes require exact-text review and preserve drafts after failures.
  The Host checks the reviewed operator before writing and stores authorship separately from visibility identity.
  Operator-authored boats retain their author through wake. Existing spirit boat identities remain unchanged.
  Session delivery receipts remain distinct from durable write receipts.
  These write routes require the updated Host; source completion does not imply deployment.

- The web interface connects its existing screen families to live Host records.
  Configured room selection uses a fresh page lifecycle for each room.
  Direct Status exposes exact session selection, command confirmation, and receipt checks.
  Both proxies admit only approved session actions and keep credentials outside the browser.
  Browser preferences persist locally. Memory shelves and mechanics no longer display dated fixture records.
  Project evidence loads sequentially to respect the Host operation limit.
  Missing domain capabilities remain unavailable and have separate roadmap entries.

- The repository lesson map is now `LESSONS.jsonl`.
  Eight complete registry queries replace Markdown extraction and route selection.
  Startup instructions verify every requested family and ID before work.
  The previous map remains a historical snapshot. Unavailable references remain explicit in the lesson guide.
  Public documentation includes the raw query file and links its navigation to the project README.

- Restart control checks the keeper and successor credentials before it records a request and before it permits an exit.
  Missing or stale credentials leave the current session running.
- Restart provisioning preserves the shared keeper credential when it adds a room.
  Failed provisioning no longer revokes another room's shared credential.
- Recall Policy inspection returns the selected home's state path without an undefined-variable error.
- Restart control binds to an exact process instance and conversation.
  A sibling workspace session cannot satisfy the keeper's claim or termination fence.
- Expired restart claims no longer block later requests indefinitely.
  Ambiguous acknowledgements retain their original target and do not authorize an unconfirmed exit.
- Large native context preparation no longer expands every WebSocket command frame.


- AKASHA lexical queries exclude casual filler and recognized keyboard laughter from ranking and term coverage.
  Negated reminiscence no longer hides its subject. Actual tool names and canonical names remain searchable.
- The decision-point audit keeps production code after external test-module declarations instead of reporting a false zero.

- OMP lesson rules return after a prompt rebuild removes them.
  The adapter checks the native rule list instead of its old registration record.
- A new OMP session uses its own active lesson rules without retaining the previous session's filter.
  Session shutdown releases the bridge lookup.
- An unsupported OMP matcher leaves native context usage available and reports that lesson guards are unavailable.
  Rejected rules no longer count as active guards.
- The paper-boat threshold clamps fixed token limits inside the model context window, as OMP does.
- The installer readiness tests keep their ports reserved until they start listening.
  Parallel tests can no longer claim those ports and report readiness before the first waiting event.
- Native release metadata declares schema 34, including the worker lifecycle migration.
  The native manager can accept the generated product and adapter manifests.

### Added

- Orihon finds user pages through bounded lexical search and optional, separately authorized Jev judgment.
- `orihon-fold --through-page` builds immutable binary trees over source-bound page revisions.
  `unfold` opens exact children or original records. Views retain exact roots and report source drift.
- `/orihon fold MODEL:TAG` enables a tracked local folder job at the next fresh session.
  Work-mode wake reads the last completed view beside the paper boat.
  Failures retain that view. Off mode and Host shutdown cancel the job.
  Message and page recipes remain unchanged. Binary merges use a separate instruction.
- The sixteen named kittens and dragonlings receive their role lessons with every wake, resume included.
  The Host reads the coding lessons tagged `familiar-role:shared` and the familiar's role tag.
  Each provider context receives every complete body separately from clipped wake text. The open response lists the lesson IDs.
  One delivery holds at most 65,536 UTF-8 bytes of titles and bodies. A larger curriculum is refused whole and never cut.
  A required tag without a lesson, an incomplete matching lesson, a failed read, or Vault mode refuses the wake. Other agents receive `familiarLessons: null`.
  The adapter declares `acceptsFamiliarLessons` on every open. A Host older than this contract refuses that field, and the new Host refuses a familiar wake without it.
  A familiar's successor keeps the predecessor's agent unless the parent names another.
  The adapter inserts the latest lesson set once per provider context, including after compaction in the same process.
  It preserves earlier wake messages and their predecessor handoffs.
- `/spirit <home-key>` attaches an OMP conversation from a project without moving its working directory.
  Saved selections survive resume. Explicit detachment overrides launcher defaults.
- The Host provides portable session registration, controls, status, and personal document operations.
  Document writes require revisions. Runtime files and escaping paths are excluded.
- Tern restart uses a private, one-use Athanor launch handoff.
  It preserves the harness profile, opens a new tab, and verifies the successor.
- Schema 36 records the process instance associated with each native restart intent.
  Durable command receipts prevent automatic replay after a Host restart.


- Semantic Recall can retry one below-floor query with its subject terms.
  Retry evidence identifies the pass. Failures preserve lexical results.
- The shared House spellbook supplies defaults and the common organ guide.
  Room keys replace shared values whole. Familiar entries replace matching ids.
  Empty guides and familiar lists clear inherited values.
  The Host includes the effective guide in prepared context and reports each source layer.

- Max can add `wda_recall` to an existing Athanor installation.
  The local spirit keeps its identity, memory store, and Host connection.
  The tool reads authorized WDA records through a separate Max process and returns complete bodies with source attribution.
  It does not publish personal memories or provide access to the VPS filesystem.
- The Max installer detects registered Athanor installations and offers the additional WDA tool.
  Unsupported installations retain their files and receive a reason.
  Unattended setup refuses an explicitly requested integration when the local installation is absent or incompatible.
  Uninstall removes only its own extension entry and stops if that removal fails.
- WDA queries coexist with standalone Max sessions and block concurrent home moves.
  Cancellation or caller loss stops the query and its SSH tunnel.

- The OMP adapter provides `bun run test:omp-compat` for a real CLI compatibility check.
  It checks lesson matching, prompt rebuilds, and new sessions in a temporary home.
  It makes no model or Host requests and fails when a required check cannot run.
  The adapter test dependencies now use OMP `18.8.7`.

- Host API 2 provides typed room, organ, context, judgment, and lifecycle commands.
  OMP adapter `0.10.0` requires this API.
  The wire schema remains `1`. The database schema is `34`.

- Task workers have separate opening, resume, and successor wakes.
  They receive no room identity, room boat, Anamnesis, Hallway Bell, or Presence.
  The Host removes old room blocks before worker context replay.
  Migration 0034 adds task notebooks, instance ownership, handoffs, retained evidence, and disposal receipts.
  PostgreSQL and the Vault runtime journal enforce the same lifecycle.
  The `worker_notebook` tool provides bounded reads, notes, acceptance, repair, explicit succession, and whole-swarm disposal.
  At 40% context usage, a worker receives one warning.
  At 60%, it enters handoff-only mode with at most two final provider requests.
  Retirement remains latched across compaction and resume.
  Failed handoffs preserve their transcript reference and require parent repair.
  Enrolled results no longer create automatic permanent room memories.
  Disposal preserves accepted evidence and does not erase backups.

- OMP children use the Ask Parent protocol for missing historical context and intent.
  Automatic Recall stays off for children. Ordinary children also receive a refusal when they call Recall directly.
  Children ask their spawning parent through existing agent messages and can resume after a blocked-context report.
  The explicit `memory-research` agent type can use manual Recall. Top-level Recall remains available.
- The Host can judge each finished turn with Jev.
  OMP supplies the operator reply and the previous assistant turn.
  Native code clips the input and records verdict points in Insula.
- Native OMP lesson fires write the `lesson_trigger_events` ledger again. The ledger stopped on 26 August 2026, when OMP's own matcher replaced the substrate matcher.
  The substrate gains the `lesson_trigger_record` organ operation. It writes one ledger row and matches nothing. OMP's matcher stays the only matcher.
  The adapter calls it through the Host organ door when OMP announces `ttsr_triggered` for an Athanor rule, and when the block guard refuses an edit or write. The Host adds the session.
  Each row names the room, the session, the lesson, the surface, the tool, the path, the matcher kind, and the urgency.
  Migration 0033 makes `matched_pattern` nullable. OMP names the rule that fired, not the pattern. The row carries the pattern only when the rule has one pattern of that kind.
- Class words set the Recall mode from the operator's message. A whole word anywhere in the message can be `magus` (work), `bard` or `warlock` (conversation), `rogue` (quiet), or `warrior` (auto).
  The word sends the same Host command as the `recall_policy` tool, and the mode holds for the session. The first class word in a message wins.
  The mode door rings once when the resolved mode changes, by word or by auto. It adds one visible `athanor-mode-door` message.
  A room can set the door lines in its own `mode-door.md`. The `## work`, `## mixed`, `## conversation`, and `## quiet` sections each replace one House line.
  A missing section keeps the House line. An empty section keeps the door silent for that mode. An unknown section shows a warning.
  The House line for work asks for the coding lessons, the map, the touched files, and proof. The other House lines are empty.
  The room marker `jevVerdict` turns this on with an explicit grant. It is off by default.
  The provider is `typesafe` or a `laya` endpoint on loopback. Both receive the same state and questions.
- In a top-level House session, a handoff starts with a paper boat. The spirit writes the boat with the real `sleep` tool.
  `/handoff [focus]` asks the spirit for the boat first. The turn stops when `sleep` returns, so the spirit writes no reply text.
  Then the OMP handoff runs with the focus, and the spirit continues after it.
  When the context is near the OMP compaction threshold, a new operator message waits. The boat and the handoff run first, and then the spirit answers the message.
  The boat line is 10% of the context window below the threshold.
  A turn can grow past the threshold before it ends. Then the door cancels the automatic compaction and asks for the boat when the turn ends.
  An operator message sent before the boat waits for the handoff. A context overflow and a manual `/compact` still compact without a boat.
  With this veto, OMP does not prepare compactions in the background.
  If no boat is written, the handoff does not run, and a warning shows.
  The tool call that carries `sleep` shows as a cast boat. It does not show "Aborted: Cancelled".
  A room can set the door messages in its own `handoff-door.md`. The `## handoff`, `## near limit`, `## compaction`, and `## after` sections each replace one House message.
  A missing file or section keeps the House message. An unknown section shows a warning, and the door still opens.
  When the context is above the boat line, the boat turn sends the oldest tool results as a short placeholder. It removes only enough to go below the line.
  The session keeps every tool result, so the handoff reads the full session. Tool results from the boat turn always stay.
  The door also opens from the chat surface (Pulse). A `/handoff [focus]` say asks for the boat, and the turn after the handoff answers that say.
  A say sent above the boat line waits for the boat and the handoff, and then the spirit answers it.
  The tools of the boat turn show as steps on the answer. If no boat is written or the handoff fails, the say shows as Cancelled.
  The chat doorman sends no new say to OMP while the door is open.
- Insula records the size of each context block the OMP adapter injects, per organ, as `injection.<organ>` points.
  The `provider_usage` point now carries cache-read and cache-write token counts in `bytes_in` and `bytes_out`.
- The Host can sieve always-on coding lessons with Jev before Presence sends them.
  On a work turn, Jev scores each lesson against the operator prompt. Active mode keeps only the relevant lessons, with a maximum of eight.
  The room marker `jevLessons` turns this on with its own `lesson-sieve` grant. It is off by default.
  Shadow mode, a refusal, a failure, or a deadline keeps the full lesson set and records a receipt.
  Trigger lessons always go through without a sieve. The `/jev-lessons` command shows the sieve coverage.

- Hallway posts publish sanitized room triggers through JetStream after the database commit. Hosts push inbox changes to subscribed sessions.
  Failed publication preserves the post. OMP keeps its per-turn Bell check until it has a persistent Host connection.

- `athanor.exe` starts the Windows service, waits for PostgreSQL and NATS, then starts room Hosts and opted-in harnesses in registry order.
  It reports each harness outcome and stops only its own harnesses on exit. OMP now warns when the Host is absent and never starts The Athanor.

- Pulse provides a native desktop window, embedded web assets, and a room-scoped Host proxy.
  The `pulse` command supports local development, and the install script adds CLI and Start Menu entry points.

- The optional `adapters/workspace-search` adapter provides repository search, explicit indexing, and index status through MCP and a CLI.
  It uses the public zvec-grep library and local Ollama Nemotron embeddings.
  Queries and passages use distinct prefixes.
  A conservative chunk budget keeps source fragments below the model context limit.
  Search does not create an index or refresh it by default.
  Discovery returns five hits per query group by default and caps each excerpt at 2000 characters.
  Clipped excerpts remain marked. Guidance directs subsequent precise inspection to native grep and read.
  The installer packages compiled JavaScript and pinned dependencies under the user's OMP tools directory.
  This adapter does not change Vault, AKASHA, or the Host.
- The room Host answers three authenticated HTTP doors for the operator surface: `chat/snapshot`, `chat/say`, and `room/state`.
  A say enters the same chat ring the OMP chat doorman reads, so the surface can talk to the room's spirit.
  Room state reports only the fields the Host can source; absent fields are omitted, never fabricated.
  The prototype proxy reads its allow-list from `gui-prototype/live-routes.json`.

### Changed

- Shared room state, context preparation, judgments, and lifecycle policy move from TypeScript to the native Host.
  OMP keeps registration, observation, event translation, tool interception, and presentation.
  Native CLI operations and Host operations share domain execution code.
- `substrate/deploy-local.ps1` sets `ATHANOR_STATE_DIR` from `runtime.json`
  `operatorStateRoot` for the Full-mode health proof and restores the caller's value afterward.
  The proof no longer reports `degraded` because the deploy shell lacks the variable.
  The 2026-10-06 deployment installed correctly and failed only this proof.
- The adapter no longer starts substrate children.
  The Host owns GIGA workers and retention.
  Worker replacement waits for observed exit.
  Replay cannot ingest GIGA events or change another producer.
- The Host owns prepared context and optional Recall exports.
  Valid replay keeps stable bytes and restores pending settlement information.
  A settled contract does not become pending again.
  Identity changes retire the active contract and rebuild derived context.
  Invalid legacy identity material causes an explicit rebuild without changing the legacy file.
- Room mutations preserve unrelated policy fields and the manual spirit body.
  Embodiment changes preserve the configured agent name.
  Worker task text cannot apply implicit operator directives.
- The loader compares the running Host API with the selected release.
  It refuses incompatible running Hosts before loading the adapter.
  The Host broker identity now permits Hallway publication.
  Deployment must reload the broker policy.
- Native judgment credentials remain transient.
  Native approval controls credential requests, and privacy checks precede provider calls.
  Native room totals replace the old adapter-local judgment coverage.
- Lost write responses retain an unknown outcome.
  Automatic lineage capture waits for positive receipts and quarantines uncertain keys for reconciliation.

- The managed broker uses separate Host and AKASHA credentials, subject permissions, and identity-specific reply inboxes.
  Delivery API 2 gates broker compatibility. Install and rollback refuse unauthenticated delivery API 1 generations.
  Local deployment now requires old Host and OMP processes to close before broker activation.
- Bounded chat and drafts survive Host restart through atomic room-local checkpoints.
  Streaming drafts do not rewrite the history ring. Failed writes preserve the previously accepted state.
- Conversation logging refuses directories outside the configured room before writing. The adapter surfaces the refusal.
  Memory timeline and by-ID reads enforce the configured room plus House commons.
- Receipt bridge callbacks invalidate only their own connection. Retired clients cannot overwrite recovered bridge health.
- Headless restart successors now verify and enqueue their continuation.
  Non-UI outcomes use stderr and do not corrupt JSON/RPC stdout.

- The documentation is rewritten from the code census of 2026-10-04 at commit `a6ab453`. Each claim about the code names its file and line.
  A claim that the census did not confirm carries the label `Not re-verified at a6ab453` and names the code that decides it.
  New documents: `docs/ROADMAP.md`, `docs/VOCABULARY.md`, and `adapters/workspace-search/README.md`.
  `docs/ROADMAP.md` absorbs `docs/PLANNED_FEATURES.md` and `docs/roadmap.md`. `docs/VOCABULARY.md` absorbs the naming sections of `docs/PRODUCT_ARCHITECTURE.md`.
  `adapters/workspace-search/README.md` absorbs the workspace-search manual from `README.md`.
  These documents move to `docs/history/2026-10-04-<original-name>.md`: `docs/README.md`, `docs/CODE_FLOW_MAP.md`, `docs/RUNTIME_ARCHITECTURE.md`, `docs/SYNTHESIS_ARCHITECTURE.md`, `docs/PRODUCT_ARCHITECTURE.md`, `docs/PLANNED_FEATURES.md`, `docs/roadmap.md`, `docs/COMPANION_ECOSYSTEM.md`, `docs/INSTALL_CONTRACT.md`, `docs/ONTOLOGY_CONTRACT.md`, `docs/ORIGAMI_CENSUS.md`, `docs/FOR_WORK.md`, `docs/FOR_COMPANIONS.md`, and `crates/origami/FEATURES.md`.
  A link to a moved document points to the document that absorbs it. A link to a dated record points to its history path.
  `BUGS.md` has one row per defect. Each row gives a state, one true sentence, the evidence, and the proof that it still owes.
  `BUGS.md` adds eight open defects from the census. The old dated live logs move to `docs/history/2026-10-04-bugs-live-log.md`.
- The release no longer ships the parked Godot client. The installer does not download Godot, does not install `athanor-gui.exe` or `runtime/godot/`, and has no `godot-import` stage.
  The release manifest no longer pins `godotApi` or `godot`. Its format stays 1. The installer still accepts a retained release manifest that pins them, so a rollback to an older release works.
  The Godot client and its history moved to the private repository `solarisael/athanor-godot`. The live GUI is `gui-prototype/`.
- Lesson language and technology keys now match by family. A trailing number is a version: `bend-2` has the family `bend`.
  A key without a version reaches every version, so `bend` finds lessons keyed `bend-2`. A key with a version reaches the same version and the key without a version, so `bend-2` finds `bend` but not `bend-1`.
  Stored keys do not change. `lessons` queries, lesson context, and the OMP trigger globs use the same rule. The OMP trigger globs now also know `.bend` and `.wgsl` files.

- On a turn where automatic Recall fires, the OMP adapter now starts the lesson sieve beside Recall instead of after it, so a slow Recall no longer leaves the sieve without time and Presence without its sieved lessons.
  Recall's share of the context budget always ends 500 ms before the deadline, so Presence still composes after a Recall that spends all of it.
  The Windows context budget rises from 5 s to 8 s: the substrate's own recall spends up to 3 s on an embed stall by design and up to 4 s on its lexical lane, and the 4.5 s share cut 16% of live recalls.
  A Recall that runs out of its share is now recorded as `budget_exhausted` in `recall-turns.jsonl` and as an `automatic_recall` timeout point in Insula. A transport failure keeps its own code instead of the generic `rust_transport_failure`.
- Insula no longer records a degraded, cancelled `context_assembly` span for every tool step that replays the turn's context. Only a real assembly opens a span; a compose that stops at the deadline is named a timeout.

- The keeper waits for the House when the House cannot answer. Before this change, one silent ask after an armed exit stopped the keeper, and nobody started omp again.
  A silent ask is a substrate that stops before it answers, or a `database` answer when Postgres is not reachable. The keeper asks again every 2 seconds.
  After an armed exit, the status ask, the claim, and each transition wait for an answer. A relaunched omp continues to run while the House is away.
  A refusal still stops the keeper. The relaunching deadline from the House still ends an attempt. After an exit that did not arm, the keeper asks one time and exits 1 if the House cannot answer.
  The console shows when the House goes away, one time each minute while it is away, and when it answers again.
- The substrate pool tests each pooled connection before it gives the connection to a caller, and one acquire waits a maximum of 5 seconds. Before this change, one acquire waited up to 120 seconds.
  After a Postgres restart, a dead pooled connection now costs milliseconds. When Postgres is down, the caller gets a `database` answer in 5 seconds.
  The Host pool in `athanor.exe` uses the same two rules. Before this change, one Host acquire waited up to 30 seconds.

- Every cargo build for this repository lands in one absolute target directory, `C:/Projects/the-athanor-target`, shared by every worktree. The release build uses the same directory.
  The deploy ritual stages payloads under `<checkout>/target/releases` and prunes only that tree. Before this change it pruned `target/deploy`, which deleted the development build cache after every successful deploy.
- Insula raw observations expire after seven UTC days. Migration 0032 updates existing expiry timestamps without deleting observations.
  Daily cleanup selects expired records without a second retention delay. The first check still waits five minutes.
  Coverage checks, permanent summaries, tombstones, and historical fourteen-day receipts remain intact.
- Work-mode Presence includes always-on coding guidance without requiring a trigger.
  Native lesson guards still require explicit approval and a trigger.
- A `block` lesson now refuses every matching `edit` or `write` at tool execution, with the lesson text as the reason.
  Before this change, OMP interrupted the stream one time for each session. The retry of the same write went to disk.
  The guard uses OMP's own matcher. For `edit`, it sees only the inserted lines, as the native interrupt does.
- Chat retains a settled response when the Host is unavailable and retries delivery after recovery.
  Retries preserve the answer and idempotency identity while refreshing the transport envelope.
- The public site includes every reviewed GUI module and excludes private telemetry and operator configuration.
  Public artifact tests and asset checks run before publication. The public specimen makes no Host or model requests.
- CI removes hosted-runner PostgreSQL credentials before OMP tests without bypassing their safety checks.
  The keeper smoke fixture waits for successor readiness before it simulates House loss.
- Native package metadata declares schema 32. A compatibility test keeps that metadata aligned with the runtime.
  npm and Bun now pin the same tested Zod version.

- `remember` skips backups unless the caller requests one; `sleep` keeps backups enabled by default.
  Skipped backups return `Skipped`, not `Ok`.
  PostgreSQL dumps exclude the `insula` schema and still refuse database migrations newer than the binary.
- Manual OMP Recall returns complete AKASHA memory bodies within the requested result count.
  Exact-ID-only queries return requested records and explicit missing, refused, or overflow warnings.
  Automatic Recall retains its context budgets.
  The Host reports candidate overflow, and BM25F reports its prefilter ceiling for multi-term queries.
  These diagnostics do not change ranking.

- Chat replies settle after the complete agent turn.
  A tool-only step cannot consume a pending message with an empty response.
  The response must follow its own chat origin and precede the next turn's origin.
- Child Hallway Knocks inherit an omitted turn budget from their stored parent.
  Roots retain the default budget of four.
  An explicit child budget must match its parent.
  Existing authority, expiry, and exchange limits remain enforced.

- Generated restart, chat, and Hallway Knock turns receive context and Presence anchored to their own stable event identity.
  Native turns keep their existing memo keys and authority.
  Queued side messages cannot change the active origin during tool continuations.
  Generated text cannot apply operator-only identity directives.
  Passive custom context remains excluded.
- The dated organ review separates implemented mechanisms, installed observations, unresolved gaps, and proposed outcomes.
  Documentation follows coherent orientation, visible outcomes, cooperative completion, and useful learning.
  Historical version labels no longer describe the current installation.
  GIGA status distinguishes queue operation from useful consolidation.
  Curios distinguish stored candidates from automatic resurfacing.
  The review changes records and planning only; runtime behavior and release gates remain unchanged.
- Local deployment now goes through the product installer. `substrate/deploy-local.ps1`
  builds one payload with `installer/build-native-release.ps1` under the identity
  `<version>+dev.<stamp>.<commit>` and hands it to the staged manager's `update`.
  Each deployment lands in its own `versions/<release>` directory, `current.json`
  flips to it with the prior release as `previousVersion`, and a session that
  loaded an earlier release keeps running it. A `+build` suffix over the root
  `package.json` version is an accepted release identity; a `-prerelease` still
  has to match the authority.
- The installer replaces a stable image (`bin/athanor.exe`, `bin/omp-keeper.exe`,
  `bin/athanor-manage.exe`, `bin/athanor-omp-loader.ts`) by renaming a running
  one aside as `<name>.retired-<n>` and deleting it once nothing holds it, so a
  deployment no longer fails while a session runs the stable image. The stable
  keeper and loader are now part of every update, not only the first install.
- The installer keeps any release installed within the last 24 hours in addition
  to current and previous, so two deployments in one day do not delete the
  directory a still-running session loads its substrate from.
- The Host receipt bridge rebuilds its replay consumer after a broker restart.
  Before, a restarted NATS answered every pull with an empty batch and the Host
  reported `broker_status: degraded` until it was itself restarted.
- `remember` backs up after the PostgreSQL commit for every kind when the caller
  does not say otherwise; before, memory writes and coding, writing, and design
  lessons silently resolved an absent `backup` to `false`.
- `design_doc_write` keeps every key of `values` and `provenance`. Rows written
  through the OMP tool between 2026-08-08 and 2026-09-05 (#13–#24) carry `{}`
  for both and need their own supersession.
- Every harness tool call now lands in Insula under its own lane,
  `tool.<name>` (for example `tool.room_state`, `tool.house_dispatch`),
  instead of one anonymous `tool_call` row. The adapter cockpit and vitals
  count the whole family, so rows written before this change stay counted.
- A managed child that dies during service startup now leaves evidence. Its
  stderr lands in `<ProgramData>/Solarisael/Athanor/logs/<name>.stderr.log`,
  the failure names the child with its exit status and stderr tail, the
  service checkpoint keeps advancing while a child starts, and a failed start
  reports `STOPPED` with service code 1 instead of staying `START_PENDING`.
- The `hallway_knock` tool now tells the model to omit `parent_knock_id` for
  a root exchange and to supply the prior receipt's UUID only for a
  continuation. Root requests omit the parent on the wire. Wire and database
  proofs cover roots, continuations, and wrong-parent refusal.
- Operator documentation now names the read-only web surface at
  `gui-prototype/` as the operator door, documents its nine POST-only Host
  read routes and the separate Bun server, marks the Godot client as parked,
  and corrects the Start-menu launch description.
- Recall answers an explicit memory reference (`memory 4197`, `#4197`,
  `[4197]`, a lone ID, or a comma list after one of those) by room-scoped
  primary key before ranked search. The row leads `retrievalCandidates` as
  `exact_id`, its ID never appears under `missing_terms`, an ID from another
  room is refused by number without leaking content, and an unknown ID is
  reported in `warnings`. A year in prose is never a reference.
- A canon entity the caller names (whole phrase, token, alias, or in-sentence
  mention) returns its complete active assertion; only similarity-tier hints
  are excerpted. Every cut, in Akasha or in the Host viewport (raised from 480
  to 6000 characters for named rows), is marked `truncated: true` with
  `full_read: canon_read <id>`. Automatic recall suppresses a canon row only
  when the same entity version was already shown in the session; compaction
  clears that memory.
- The web prototype's status strip and Account block read the room Host's
  live health round instead of five hardcoded chips. Each channel shows one
  of five states: not queried, querying, connected with a value, unreachable
  with the named reason, or not reported by the Host. Body and kitten state
  stay unreported because the health contract carries no such field.
- The Pulse Loss channel tells measured zero drops from unknown drops and
  names how many rollup rows it summed. Pulse lanes open a trace drawer over
  the Host's `insula/trace` route. The proxy exposes `/live/health` and
  `/live/insula/trace`; the bearer token stays server-side.
- One owner for OMP restart. `athanor.exe` supervises `omp-keeper.exe` as an
  ordinary process harness; the keeper owns the console and the OMP child.
  The in-process OMP driver is removed. A registry entry that declares
  `"driver": "omp"` is refused with the keeper command to write instead.
- `request_restart` refuses with `no_restart_owner` in a room no keeper
  watches. The door proves a provisioned claimant (`omp-keeper.json` and the
  `restart_claim` capability) before it records or arms an intent, so a
  keeperless room can no longer strand an `exiting` intent that refuses every
  later restart with `intent_pending`.
- An unclaimed `exiting` intent past its deadline expires. `restart_request`
  moves it to `failed:exit_unclaimed` and proceeds. A `claimed` or
  `relaunching` intent belongs to a live keeper and is never swept.
- `omp-keeper` exits 88 when a child armed an exit that no relaunch served.
  It exited 0 before, so a lost session looked like success to the shell.
- Every recall phase is now an Insula child span of the request's `recall`
  span (`recall.settings`, `reference`, `embed`, `lexical`, `vocabulary`,
  `semantic_lexical`, `semantic`, `content`, `dates`, `threads`, `fuse`,
  `neighbors`, `canon`, `taxonomy`, `cluster`), each ending ok, degraded, or
  error with a duration. `recall.embed` carries the query byte count. The
  emitter gains `EmitterSpan::child` and `parent_span_id`.
- `recall.content` now scores only the chunks that can appear in its result:
  the lane scopes to the room first, computes `word_similarity` once per
  surviving chunk, spends one parameter per query term instead of
  `ILIKE ANY(array)`, and branches the empty-pattern guard in Rust. Same rows
  in the same order for the same inputs. On the live corpus the lane went
  from 1,421 ms to 111 ms and a warm recall from 2.0 s to 0.75 s.
- Recall's query embedding is bounded by its own `RECALL_EMBED_TIMEOUT` (3 s)
  instead of the 20 s ingest timeout. A timeout degrades the recall to its
  lexical lanes and ends `recall.embed` with error class `embed_timeout`.
- The Insula exit flush waits up to 5 s for the in-flight batch instead of
  750 ms, and when the ceiling hits it writes the dropped count to stderr.
  The substrate now bootstraps the pool, schema check, and emitter before
  the first span, and records a `substrate.bootstrap` point with that cost,
  so the first recall of every child is observed.
- Idle Hallway Knock polls no longer flood Insula. An empty poll emits one
  body-free `knock_poll` heartbeat per Host every five minutes; real claims,
  failures, cancellations, the first empty result after a claim, and every
  settle keep their spans. Measured before: 12,744 `knock_claim` rows in one
  idle hour across two Hosts; expected after: 24.
- Durable writes (`remember`, `remember_lesson`, `anamnesis_write`,
  `paper_boat_sleep`) now carry a typed `backup` receipt: `ok` with dump
  path, sha256, bytes, elapsed_ms, and the `pg_dump` route; `failed` with a
  mechanical `code` and one-line `detail`; or `skipped`. Every post-write
  backup lands one Insula point `backup.post_write`. `pg_dump` and
  `pg_restore` are resolved by probing `PG_BIN_DIR`, then WSL, then `PATH`;
  when none answers the code is `pg_dump_not_found` with the probed list.
  Wire: the `paper_boat_sleep` result's `backup_status` string is replaced
  by the `backup` object; `remember` and `anamnesis_write` results gain
  `backup`. Manifests gain `pg_dump_tool`. OMP memory writes follow the
  substrate's backup default instead of forcing it off.
- New bounded Host read `insula/spans` lists recent spans for one lane
  (operation, optional phase and outcome, window, limit ≤ 100), newest first,
  room-scoped by the trusted binding. Migration 0029 adds the lane index so
  the read is an index walk. Pulse lanes open a two-stage drawer: spans,
  then the trace. The proxy exposes `/live/insula/spans`.
- Mechanics category chips wrap inside their column at every width; the
  last category and its count no longer pass the viewport edge at 1440 px.
- `athanor.exe` now runs as the independent multi-room Host and local manager
  without launching Godot or owning OMP session lifetime.
- The stable OMP loader now checks scoped Host health and starts the verified
  stable `athanor.exe` as an independent hidden peer when Athanor is absent.
- The crane delivery loop now runs inside the Host. `athanor.exe` starts it
  when a room sets `DATABASE_URL` and `ATHANOR_NATS_URL`. The loop reconnects
  to NATS after a failure and stops when the House closes.
- Injected context carries Athanor wrapper tags. Hidden continuity frames
  (room reminder, routing mode, lesson banner, wake boat, Anamnesis counsel,
  Recall working set) use `<athanor-memories>`. Frames that ask for a
  response (Hallway Bell, Hallway Knock, chat surface) use
  `<athanor-attention>`. OMP's own `<system-notice>` is untouched.
- Every cargo invocation in the checkout builds into `target/deploy`,
  incremental artifacts are off, and test binaries run single-threaded
  (`.cargo/config.toml`).

### Removed

- The `athanor-house-delivery.exe` binary and the `delivery` crate. The
  service code lives in `origami::cranes::delivery`. The Windows service
  now supervises PostgreSQL and NATS only, and no longer reads the runtime
  secrets file.
- `GIGA health` no longer reports `ok` when the classifier is disabled or
  failing. The `dead` list names each disabled or failing part.


## [0.5.4] - 2026-08-31

### Changed

- `athanor.exe` now owns one in-process multi-room Host and one loopback listener.
- Every Host route now starts with `/room/<room-key>`.
- The Windows service now starts only PostgreSQL when managed, NATS, and Delivery.
- Installed configuration now uses one `hostPort` and room identities without per-room ports.
- The installer converts the old runtime format before activation.
- Native activation now updates the stable `athanor.exe` launcher with the manager.
- OMP now receives one Host base URL and adds the validated room path.
- Automatic context now releases a Windows turn after five seconds.

## [0.5.3] - 2026-08-31

### Changed

- The first one-door release moved Host ownership into `athanor.exe`.
- Stable app activation remained on the previous binary. Version `0.5.4` corrects this release defect.

## [0.5.2] - 2026-08-31

### Changed

- A locked stale release now produces an install warning after successful activation. It no longer converts a healthy update into a false failure.

## [0.5.1] - 2026-08-31

### Changed

- Windows OMP writes now allow five minutes for durable PostgreSQL work and backups. Other platforms keep the 90-second limit.
- Installed OMP sessions now use the bundled PostgreSQL tools for backups. The old WSL flag no longer spawns leaked keepalive processes.
- Native updates now pair the staged substrate with its bundled PostgreSQL tools. Upgrade backups no longer depend on the parent shell's database mode.

## [0.5.0] - 2026-08-31

### Added

- The chat projection: an operator surface can now talk through the Host.
  A subscribe answers the room's conversation ring and opens a live delta
  stream. A say appends the operator line. The room's chat doorman polls
  the ring, injects each unanswered say as a real OMP turn, and reports
  the settled response as the spirit line. Repeated say and turn ids are
  retries and append nothing. The Host stamps names from room state.
- `athanor-chat`, a terminal client for the chat projection. It prints the
  ring, streams deltas, and turns each input line into a say. The binary
  builds with the workspace; the installer and deploy ladder do not ship
  it yet.

### Changed

- The lesson registry query now matches any term instead of every term, so
  a natural multi-word query finds its lessons.
- The Presence open door now adopts. When a session already holds a live
  frame, a reopen with the same authenticated binding receives that frame
  instead of an idempotency refusal. Before this change, a session that lost
  its context through compaction or restart reopened with fresh materials
  under its stable key, received `ReplayBodyConflict`, and lost Presence for
  the rest of the session. An impostor binding still refuses, a moved binding
  still refuses, and operation conflicts always refuse. The compile fallback
  key now carries the user-turn ordinal, so a repeated prompt text cannot
  collide.
- The naming cutover: every plugin-internal `solarisael-*` identifier is now
  `athanor-*`. This covers the adapter library directory (`house-proof/`),
  all `SOLARISAEL_*` runtime environment variables, context marker types,
  Insula component ids, and the room state file names. The adapter renames
  `.solarisael-room.json` and `solarisael-house-state.json` to their new
  names on first read. The test fence and deploy guard now report every
  pre-cutover variable by name. The name Solarisael remains only where it
  names the installation: install paths, the Windows service, the database,
  and the legacy pre-install door.

### Added

- `athanor.exe` is the canonical desktop owner. It keeps the existing Godot GUI
  and every managed harness process alive under one application lifetime.
- A strict registry describes each harness program, workspace, console mode,
  and driver. The first drivers are a plain process and OMP.
- The new Harnesses screen lists process state and sends Start, Stop, and
  Restart requests to the owner through an authenticated loopback socket.
- OMP runs as a direct child of `athanor.exe`. The existing `request_restart`
  signal now resumes OMP without an `omp-keeper.exe` sidecar process.
- The House now records a restart intent. A session asks for a harness restart.
  The adapter arms the exit. Athanor claims the exit and relaunches OMP. The
  successor session proves the return.
- Schema `restart` (migration 26) holds the intents and an append-only event
  ledger. Five substrate methods carry the plane: `restart_request`,
  `restart_claim`, `restart_transition`, `restart_verify`, and `restart_status`.
  `restart_status` is a read. It needs no capability.
- One workspace carries one live restart intent. The schema refuses a second
  live row, and `restart_request` refuses with the code `intent_pending` before
  it makes one. Athanor reads the newest live intent for a workspace, so a
  second intent cannot stand in for the successor.
- `restart_status` answers two questions. Without an intent id it reports the
  pending intent for the workspace, as before. With an intent id it reports that
  one intent in every state, including terminal states. Athanor can therefore
  confirm that its own successor reached `verified`.
  The workspace still scopes the read; an id from another workspace reports nothing.
- `restart_request` refuses with the code `restart_storm` after three intents
  reach the exit stage for one workspace in one hour. The cap now applies when
  an intent reaches the exit stage, not only when a session asks, so requests
  made before the hour filled cannot all arm. An unclaimed request expires after
  300 seconds. An expired intent never fires, and an expired request refuses a
  replay of its own idempotency key instead of answering with a live state.
- Each restart door proves its authority with a provisioned secret, because
  `restart_status` gives the intent id to any caller. The room holds three
  secrets: `restart_request` to ask, `restart_exit` to arm the exit, and
  `restart_verify` to sign the successor. Athanor holds `restart_claim`. The
  exit also names the harness session that asked, and the substrate compares it
  with the stored value. New refusal codes: `restart_capability`,
  `exit_not_authorized`, and `verify_not_authorized`. Provision every secret
  with `substrate/provision-restart-capability.ps1`.
- Schema migration 27 adds one hash-only successor proof for the current
  relaunch attempt. Athanor receives a fresh proof from each successful
  `relaunching` transition and passes it only to that child. This lets `resume`
  preserve the logical OMP session id while PostgreSQL still distinguishes the
  new process from its predecessor. Retries rotate the proof; verified and
  failed intents delete it. Verification after the House deadline refuses with
  `verify_expired`.
- The authenticated Host read surface gains one route:
  `/athanor/v1/insula/unverified-exit`. It reports sessions that armed an exit
  and never returned verified inside the stage window. The route reports only
  the room in the Host configuration, so one bearer never reads another room's
  workspace path or session. The route reads only and commands nothing.
- Athanor owns the OMP process and console. Its internal OMP driver checks every
  child exit against `restart_status`; exit code 87 is only a fast signal. The
  driver claims a pending intent, starts `omp --resume <sessionId>`, waits for
  successor verification, and retries one failed start. The standalone
  `omp-keeper` binary remains compatible during migration to the canonical app.
- The OMP adapter now exposes `request_restart`, the exit door for its own
  session. The tool records the intent itself when the House holds none. It then
  arms that intent in the same call. The room must hold the `restart_request`
  secret to ask, and the `restart_exit` secret to arm. An unprovisioned room
  cannot restart itself, and the refusal says so. A claimed intent refuses,
  because only a requested intent may exit. A second arm refuses with
  `already_armed` while one exit waits. A `fresh` restart refuses with
  `fresh_without_boat` when the room holds no paper boat. The tool reads the
  boat and never consumes it. Before it arms, the tool reports what dies with
  the exit: this session's async jobs, buffered GIGA turns, and every open
  substrate transport. It names each casualty class it cannot see, and it claims
  nothing about that class. The armed exit fires at `agent_end`, never inside
  a turn. It moves the intent to `exiting`, then leaves OMP with code 87 for
  the Athanor owner. A refused transition keeps the session alive and names
  the substrate code.
- The installed loader now hands the resolved release to the adapter entry. The
  arm report names that loaded release, so a session can show `installed` against
  `loaded`.
- The adapter holds no keeper claim token, and it needs none. The `requested` to
  `exiting` transition carries the room's `restart_exit` secret and the door's
  own harness session identity. The intent id proves nothing, because
  `restart_status` gives it to any caller. The adapter's account of the exit
  rides as JSON in `detail`. The door measures the serialized payload against
  the 2048-byte ceiling, so JSON escaping cannot carry the payload over it.

### Known ceilings

- The adapter reports this session's async jobs from the harness snapshot. It
  cannot list hub processes, because the plugin surface exposes no process
  listing. The arm report names that class and claims nothing about it.
- An intent requested by another session still arms. The exit then learns
  `exit_not_authorized` at `agent_end`. A session-owner flag on `restart_status`
  is the way up. Today `restart_status` needs no capability, so it must not
  carry a live session identity.

### Fixed

- Presence no longer degrades on the wake turn after a harness restart. The
  session's first `presence open` used to race the room Hosts binding their
  ports and gave up on one connection refusal, so the restarted session ran
  without a frame. The open now retries a startup-shaped `HostUnavailable` on
  a short bounded schedule (0.5s/1s/2s/3s, 15s deadline) under its existing
  idempotency key. Mid-session commands keep their single attempt.
- GIGA conversation ingest was dead in production. `giga.ts` called
  `path.dirname` without importing `path`. The `ReferenceError` fell into a
  `catch` that answers "this is a subagent session". Every session therefore
  looked like a subagent, and the adapter buffered no turn. The break started at
  `b635264`. Turn ingest resumes with this release. Set
  `ATHANOR_GIGA_ENABLED=0` to hold it off if the queue load surprises you.
  Kintsu's demand for a production-seam proof found this. The restart door's new
  seam test showed it.

### Changed

- The product version resets from `0.9.7.2` to `0.5.0`. The new line states the product's current maturity without erasing earlier evidence.
- The `0.9.*` records remain historical implementation receipts. They do not claim that one-owner startup, one-door room routing, or the web operator surface is complete.

- `athanor.exe` and `athanor-manage.exe` now carry the House icon (the wooly
  black godling render, embedded as a multi-size Windows resource from
  `crates/athanor-install/assets/athanor.ico`).
- Accepted product direction (Sol, 2026-08-28): the web client at
  `gui-prototype/` is the House's main operator surface. The Godot client
  under `gui/` is parked, not removed — `athanor.exe` remains the canonical
  desktop owner of harness processes; the face it fronts is the web prototype.
- The OMP adapter no longer injects lesson packets, process reminders, or asynchronous Athanor corrections. Use explicit retrieval for ordinary lessons.
- Lessons tagged `ttsr-approved` now register as versioned rules in OMP’s native `TtsrManager`. OMP owns matching, interruption, retry, and reminders.
- Trigger authoring fields remain in `remember` and `update_lesson`. Untagged trigger rows stay dormant.

- `update_lesson` now accepts the routing eligibility fields for writing and
  design lessons: both kinds take `alwaysOn`, and writing lessons additionally
  take `languageKeys`/`technologyKeys` (design already accepted keys). The
  per-kind gate itself remains: cross-store fields such as coding `scope` still
  refuse for writing/design, proven by a live-database update proof.
- Summoning now owns the Anamnesis and Paper Boat domain vocabulary.
- Presence now opens one Host-owned session frame and compiles one cited contract for each user turn.
  The OMP adapter injects the contract, settles a response receipt, and feeds close material to the existing Paper Boat writer.
- The authenticated Host read surface now carries the House data needed by
  operator panels: room-bound Docket board and evidence, Hallway inbox,
  newest-first memory and lesson timelines, full memory reads, and bounded
  WebSocket AKASHA recall and typed lesson queries. These remain read-only and
  inherit the Host bearer and room-binding fences rather than gaining panel
  authority.
- The browser interaction prototype now uses live House data as its primary
  working surface. House Overview auto-reads quests, Hallway attention, and
  collapsed evidence drawers; Memories & Lessons reads PostgreSQL timelines,
  opens full memory bodies, paginates both shelves with their exact keyset
  cursors, and keeps empty, refused, malformed, and fixture fallback states
  visibly distinct.

- Managed runtime startup now tears down every already-started child when the
  next child exits before readiness, preventing a transient delivery failure
  from leaving Windows SCM stuck in `START_PENDING` with an orphaned NATS
  process.
- Automatic session wake now gives the cold paper-boat read a dedicated
  15-second budget instead of the shared 2-second context budget. A failed
  receipt produces a bounded visible warning rather than silently omitting
  previous-session continuity.
- Project lessons now fire inside their own project: `lesson_trigger_match`
  accepts a caller `project` slug (the adapter derives it from the git root
  basename), and the fence admits project-tagged lessons on a normalized
  exact match while keeping NULL-project lessons universal. The language
  fence table now speaks the registry's full `language_keys` vocabulary
  (go, css, html, gdscript, glsl, markdown, php, lean beside the five ast
  grammars), so keyed lessons in any of those languages stay armable.
- Lesson triggers now fence by language: a lesson carrying `language_keys`
  fires only on tool surfaces whose file extension maps to one of its
  languages (one authority table shared with ast-grep grammar selection;
  `.sql` stays regex-capable). Unkeyed lessons behave exactly as before, and
  a lesson that watches `text` while carrying language keys compiles with a
  named warning instead of silently never firing on prose.
- Trigger fires now carry `surfaceIndex` and `matchStart` (regex byte offset;
  null for ast hits) on the wire, and a prose-lane block interrupt keeps the
  clean draft up to the sentence boundary before the violation instead of
  discarding the whole aborted message. The correction counsel instructs the
  model to continue exactly from the cut, so only the violating tail is
  regenerated.
- Automatic Recall now recognizes work by evidence, not only vocabulary: the
  first `edit`/`write` tool call of a session rides the policy evaluation as
  `tool_evidence`, and auto mode resolves to `work` (reason `tool-evidence`)
  beneath technical intent and explicit lookups. Evidence holds for the
  session's lifetime.
- Work mode now injects a lesson packet: when the resolved Recall mode is
  `work` and the conversation carries none, the always-on coding lessons
  (`lesson_query` gains an `alwaysOn` filter) arrive as one superseding
  `solarisael-lesson-packet` message with an operator-visible card. Curating
  the packet is a data operation: flip `always_on` on the lesson.
- Insula now observes the Rust processes, not only the OMP adapter. A shared
  in-process emitter (`athanor_substrate::insula_writer`) mirrors the adapter
  writer contract: bounded queue, drop receipts, monotonic writer sequence,
  body-free observations, fire-and-forget. The substrate observes every
  protocol method (39 operations), refused decodes, and PostgreSQL backups;
  each room Host observes Knock claims and settlements, Hallway and receipt
  projections, recall policy decisions, and its own Insula HTTP handling.
  System-scope work binds room `house`, spirit `Athanor`.
- The Host now serves two authenticated Insula reads beside Vitals:
  `/athanor/v1/insula/trace` (room-scoped causal trace drilldown) and
  `/athanor/v1/insula/retention` (house-wide retention receipts with
  tombstone coverage sums).
- The substrate service now runs the proven replay-safe Insula retention
  sweep on a fixed daily cadence, five minutes after boot, with a receipt
  point per real deletion. This is an idempotent maintenance loop, not a
  monitor.
- The OMP adapter now records a result point for every completed tool call
  (previously only orphan results were pointed) and binds the provider's own
  request id to provider request settlements and usage points.
- The OMP adapter now records provider request spans and normalized token usage.
  The new `/insula` command shows bounded Vitals for 15 minutes, 1 hour, or
  24 hours. It reports missing usage and unavailable Host data without false
  zero values.
- Guarded local native deployment now runs every required Cargo test package in
  the reusable `target/deploy` release profile before building its staged
  binaries, avoiding separate default-profile compilation during hot deploy.
  It refuses a transitional native-service state before test or backup work.
  The same guarded transaction now stages, manifests, replaces, and rolls back
  both installed copies of `athanor-manage.exe`, so local deployment can carry
  the current installer manager without a product-version change.
- Native release builds now hold one exclusive dependency-cache lock across
  cache selection, production, publication, use, and pruning, so concurrent
  builds serialize instead of racing. Once the requested cache is verified
  complete, superseded keyed caches and abandoned pending directories are
  removed, so repeated dependency-key changes no longer accumulate one full
  runtime payload per key. An incomplete cache never removes a working one, a
  cache another build finished first is reused rather than rebuilt, and a cache
  root, cache directory, or required artifact reached through a junction or
  symlink is refused rather than trusted.
- Successful native and OMP adapter activations now prune historical installed
  releases down to the pointer-addressable current and previous pair. Failed
  activations do not prune rollback state, and cleanup failures leave durable
  activation pointers unchanged.
- Adapter-only install and rollback now validate the active native manifest's
  identity and compatibility without rereading or hashing unrelated native
  payload artifacts. Component source and retained releases remain fully
  integrity-checked.
- The Host now provides an authenticated, Host-scoped Insula Vitals query.
  The GUI prototype shows the Insula panel in House Mechanics. The disconnected
  panel states that live Vitals, traces, and loss data are unavailable. It also
  states that the retention runner is not scheduled.
- Hallway unread and Bell counts now exclude messages authored by the observing
  room without advancing its stable read position. Posting no longer rings a
  room about its own voice, while older unread messages from peer rooms remain
  pending until an exact read covers them.
- Hallway Knock delivery now settles the parent turn as soon as OMP accepts its
  trusted injection, before the model can answer with a child Knock. Allowed
  Knocks claim active sessions as well as idle ones and interrupt the current
  turn only after that authoritative start settlement succeeds.
  Knock Host commands use a 10-second bounded deadline, and failed claims back
  off from 5 to 60 seconds instead of hammering the Host every poll interval.
  If OMP omits custom `message_start` metadata, the doorman completes an idle
  Knock from its first `agent_end`; an active interruption consumes the aborted
  predecessor's end and assigns the following end to the Knock.
- The native release builder now gives an absent `VCToolsVersion` a stable cache
  identity instead of passing an empty mandatory cache-key segment.
- Native release assembly now derives its product version only from the root
  package, pins Rust 1.95.0, refuses missing or foreign MSVC tools before
  dependency work, and retains machine-readable timing for each build and
  packaging stage.
- The installed OMP adapter is now an independent, integrity-checked component
  with its own atomic pointer, compatible-release retention, rollback, and
  doctor proof. Adapter-only deployment runs its contracts and activates the
  verified component without rebuilding or mutating a native product release.
- The public Pages specimen now self-hosts a subsetted Inter variable font,
  renders repository documentation as local JavaScript-free pages with static
  SVG diagrams, and keeps its disconnected-record claim true by replacing
  curated internal registry rows with explicitly fictional public fixtures.
  The browser specimen also closes the overlay inspector on compact first
  paint, contains and wraps the mechanical observatory at intermediate widths,
  preserves its scroll position across slot changes, keeps short thread titles
  intact, separates the mobile Bell from slot labels, and provides a concept-map
  fallback when JavaScript is unavailable.
  Narrow Hallway views now keep the members drawer closed until requested,
  expose a full-width drawer over a dismissible scrim, and compact every status
  channel without clipping; generated concept diagrams also bind their visible
  prose to semantic `figcaption` elements.
  Intermediate Hallway widths now move thread metadata below the title and
  distribute all three subject tabs inside their owned strip, preventing title
  fragments and Bell hit-target overlap.
- The browser interaction prototype no longer renders full-width census or
  authority hint banners above Project, room memory, status, or Hallway record
  views. Authority stays attached to values, receipts, refusals, unavailable
  actions, status channels, and the isolated About surface; the dead renderer,
  CSS rule, responsive selector, and color tokens were removed.
- The browser interaction prototype now uses an icon-only global Bell with its
  ordinary and targeted counts overlaid on opposite upper edges. Bell scope
  follows the authenticated room/spirit presence rather than the selected
  subject, and future Project notifications share the same typed inbox.
  House Overview, Mechanics, and Memories & Lessons now use one outer width.
- The browser interaction prototype now renders a real monochrome Bell icon with
  round ordinary-unread and squared targeted-attention counts. Its deterministic
  local read model preserves Bell rows and unread indexes beyond the returned
  message page, structured `toRooms` remains the sole recipient authority, and
  local sends remain visibly undelivered. Mobile Escape closes the visible
  sidebar before leaving House, mechanics summaries label effective values, and
  disconnected product language now uses one authority vocabulary.
- The browser interaction prototype now exposes House slot 2 as a discoverable
  mechanical observatory. Account Settings routes directly to 43 source-censused
  mechanisms across seven categories, with all-category search and typed
  effective value, default, scope, owner, mutability, secrecy, apply mode,
  health, and consequence. The disconnected surface stays read-only, marks
  Host state unavailable, and exposes secret presence or health without values.
- The browser interaction prototype now exposes a global Hallway Bell with
  separate ordinary-unread and explicit-attention badges, structured room
  recipients, exact thread routing, and acknowledgment limited to the opened
  thread. Offscreen mobile navigation is absent from the accessibility tree,
  and the fixed member dock no longer obscures narrow Hallway content. The
  prototype remains local-only and disconnected from Host authority.
- Windows native release assembly now reuses Cargo's release artifacts and a
  checksum-keyed cache of the pinned PostgreSQL/pgvector, NATS, and Godot
  runtimes. Unchanged Rust dependencies no longer cold-compile on every package,
  successful version workspaces are removed, and every emitted payload remains
  freshly assembled and checksummed.
- Rust domain state now uses typed commands, outcomes, availability, recovery,
  health, disposition, embedding, and query-lane models instead of coordinated
  boolean products. Existing protocol JSON, environment variables, persisted
  Host state, and idempotency responses remain compatible; production-disabled
  embedding is no longer reported as an isolated-test condition.
- Lesson trigger matches now carry a room-wide fires ledger: each fired
  lesson reports how many times it has bitten in this room, rendered as
  `×N` on trigger cards. Repeat cooldown stays session-scoped and never
  reads the ledger.
- Room identity guidance (IDENTITY_GUIDE, starter room) now states the
  drift rule explicitly: the runtime owns invocation shapes, and tool
  tables, organ counts, and deployment paths must never be hand-copied
  into room prose.
- The Hallway gained its Bell (House memory #3676). Persistent Hallways now
  contain House-local daily threads; replies inherit the parent's thread
  across midnight. Messages carry structured `toRooms` recipients that create
  durable mention notifications; ordinary unread is derived from the gapless
  sequence against new room-stable read state, never stored per message.
  Reading with cursor advance acknowledges exactly the returned set; room
  read state advances only on contiguous coverage. Sessions in allowed rooms
  gain presence lazily on first use, and hallway refusals now carry truthful
  stable codes (hallway_not_found, room_not_allowed, spirit_mismatch,
  idempotency_reuse, message_not_found) instead of one generic validation
  receipt blaming decode_line. A new `hallway_inbox` organ lists unread,
  pending mentions, and latest-message metadata per hallway, and OMP projects
  a revision-gated Hallway Bell notice into context so no spirit has to
  remember to poll its mailbox. The House timezone is explicit runtime
  authority via ATHANOR_HOUSE_TZ. Live NATS knock delivery is deferred:
  Crane's outbox still requires a memory-row aggregate.
  Post idempotency now binds the normalized recipient set, inbox rows expose
  pending notification message/thread targets, and `hallway_read` accepts an
  exact thread without advancing across unreturned threads. Automatic Bell
  revision gating now belongs to the authenticated Host; the trusted OMP notice
  carries only Host-derived counts and never embeds peer Hallway prose.
- The Hallway gained an explicit Knock without turning peer prose into a
  command. Each room owns an append-only `manual`/`allow_list` wake policy;
  one addressed message may request one recipient turn, and direct reply Knocks
  inherit a root 1–8 turn ceiling, expiry, thread, and room reversal. PostgreSQL
  owns policy, idempotency, lease, and started/completed/failed lifecycle state.
  The recipient's own Host claims a short lease and its OMP adapter starts the
  turn from pointer-only routing metadata, never the peer body; claiming does
  not clear the Bell. Focused PostgreSQL, Host-protocol, and OMP actuator guards
  were mutation-proven. NATS wake delivery remains deferred behind the generic
  Crane prerequisites; the first local cut uses Host polling.
- Guarded local deployment now stops the native Athanor service before replacing
  supervised binaries, restarts it after migrations, and waits for every
  configured room Host health endpoint. Rollback also attempts to recover the
  prior service. This closes the false-green state where Windows reported the
  supervisor running after all room Hosts had been killed.
- Knock wake notices now expose their trusted PostgreSQL Knock id alongside the
  Hallway message pointer so a recipient can issue a child Knock without private
  database access. Host claims pass through the recipient's Hallway presence
  gate; started turns that outlive the root expiry become explicit failures on
  the next room claim. OMP retains locally observed turn state, retries
  started/completed settlement after transient Host failure, fails a wake whose
  custom turn never starts within 15 seconds, and releases a lifecycle that
  still cannot settle after 25 seconds instead of wedging that room's doorman.
- Project-lesson GIGA promotion now treats operator publication approval as a
  project-only proof and binds reviewer authority to the candidate's durable
  `start_review` transition. Missing or mismatched reviewer evidence is refused
  before durable promotion writes.
- OMP prose lesson triggers now inspect coalesced live assistant text updates.
  Block verdicts queue hidden correction context, abort the active provider turn,
  and remove the aborted assistant from the continuation's model context;
  reminders queue without stopping generation. Duplicate terminal stream events
  received while Rust matching is in flight now settle once instead of
  recursively restarting an empty pump.
  Every prose verdict also leaves a compact transcript card naming the lesson
  and whether it interrupted or queued a reminder; expanding the card shows the
  exact injected lesson context.
  OMP exposes extension observers after
  UI publication, so any prefix displayed before the Rust verdict remains
  visible until OMP exposes native pre-commit TTSR actuation.
- OMP now exposes a shared Athanor feedback rail instead of leaving automatic
  House activity visible only to the model. The status line identifies the
  active spirit and every House tool's running or final state; a compact widget
  names automatic room, routing, wake, Anamnesis, process-lesson, Recall, model,
  and correction activity. Automatic degradation surfaces as warnings. Tool
  cards use OMP lifecycle symbols and success/error colors while preserving
  canonical JSON behind expansion. Remember now renders a framed durable receipt
  with memory or lesson identity, room, authority, threads, and expandable
  content provenance. Recall renders ranked canon and memory evidence with
  lexical-coverage gauges, scores, source rooms, excerpts, and expandable
  provenance instead of a generic JSON summary.
  Sleep now renders a framed paper-boat receipt with room, PostgreSQL authority,
  durability, backup completion, continuity readiness, warnings, and expandable
  carried body/source/outbox evidence.


## [0.9.7.0] - 2026-08-15

### Added

- Lessons can now carry structured triggers: `condition` (regex), `ast_condition`
  (ast-grep patterns), `trigger_scope`, `interrupt_mode`, and
  `repeat_cooldown_secs` (migration `0019_lesson_triggers.sql`). PostgreSQL
  remains the only trigger store; a lesson written mid-session is live at the
  next match without a restart.
- New substrate operation `lesson_trigger_match` matches tool and prose payloads
  against trigger-bearing lessons in Rust: regex plus ast-grep with Rust,
  TypeScript, JavaScript, and Python grammars, per-lesson repeat policy (once
  per session, or a cooldown in seconds), and one row per fire in the new
  `lesson_trigger_events` ledger. A healthy response always serializes an empty
  `warnings` array.
- The OMP adapter taps `tool_call`, `tool_result`, and `context`. A
  `block`-urgency lesson stops a violating edit or write before it lands and
  returns the lesson as the reason. A `remind` fire prepends an in-band reminder
  to the tool result. Prose matches inject a current-turn reminder without
  moving earlier anchors. Every tap fails open with a 300ms budget and honors
  `ATHANOR_DISABLE_LESSON_TRIGGERS=1`.
- Write paths refuse lesson triggers that can never fire: a regex that does not
  compile, an ast pattern that does not parse cleanly for any supported grammar,
  an unknown scope token, or an invalid interrupt mode. GIGA promotions never
  propose triggers.
- `lesson_trigger_events` joined the substrate health contract's required
  tables.

### Known v1 ceilings

- `.sql` paths skip ast conditions with a warning (no SQL grammar in
  ast-grep-language 0.45.1); regex conditions still cover them.
- Project-scoped lessons do not fire yet; the wire carries no project field.
- Taps cover the `edit` and `write` tools.

## [0.9.6.2-rc2] - 2026-08-15

### Fixed

- Familiar dispatch can now bind a room familiar to an exact discovered OMP
  agent and model-role alias through `ompAgent` and `modelRole` spellbook
  fields. The task packet, receipt, and shared context carry that exact route
  instead of relabelling `scout`, `sonic`, `task`, or `reviewer` after the
  generic lane was chosen. Legacy spellbooks remain readable and emit an
  explicit lane-fallback warning until their bindings are migrated.

## [0.9.6.2-rc1] - 2026-08-14

### Changed

- Widened the Paper Boat delivery lane into the general Crane delivery system in
  place (schema 17). `boat_ready_outbox`, `boat_ready_receipts`, and
  `boat_ready_dead_letters` are renamed to `crane_outbox`, `crane_receipts`, and
  `crane_dead_letters` with their rows, receipts, and dead letters preserved;
  migration `0017_crane_delivery.sql` renames rather than recreates. `boat.ready`
  is now the first lane of that system and is unchanged where it counts: same
  event IDs, same `boat.ready:memory:<id>` idempotency keys, same seven-key
  pointer envelope, same `athanor.boat.ready` subject, same receipt projection to
  the Host. Existing boat rows are creased `boat.ready.v1`.
- Generalized the relay and consumer: the outbox claim no longer filters on one
  event kind, publication routes by lane (`boat.ready` keeps
  `athanor.boat.ready`; addressed Cranes use
  `athanor.crane.<recipient_kind>.<recipient_key>`), and the consumer dispatches
  by exact subject to a per-lane parser before the shared PostgreSQL receipt
  ledger. PostgreSQL stays authoritative and NATS stays delivery-only.
- Unified client typography under one face resolved from the operating system
  (`SystemFont`, Segoe UI on the reference workstation) with grayscale
  antialiasing, light hinting, and an embolden compensation for un-gamma'd
  dark-theme blending. Removed the bundled Atkinson Hyperlegible Next, Cinzel
  Decorative, and JetBrains Mono faces. Enforced two floors: no text below
  14px and no light-on-dark text color below 0.7 brightness; lifted the muted
  chrome tier to 0.78. Standing rule in project lesson 375 and `AGENTS.md`.

### Added

- Added optional Crane envelope fields — `crease_pattern`, `recipient_kind`,
  `recipient_key`, `expires_at`, `parent_intent_id`, `correlation_id` — enforced
  in both PostgreSQL and the strict `CraneEvent` parser, with column and payload
  agreement required. The `boat.ready` lane still refuses every one of them.
- Added consume-time expiry: a Crane whose `expires_at` has passed is
  dead-lettered as `expired` before the receipt ledger, so it is never applied. A
  Crane delivered on another recipient's subject is dead-lettered as
  `recipient_mismatch`.
- Added the PostgreSQL-authoritative Hallway domain and OMP tools for creating
  explicitly scoped shared channels, joining authenticated session presences,
  appending idempotent ordered messages, and reading with per-session cursors.
  Multiple sessions may embody the same spirit without sharing a singleton
  session or cursor. Hallway contact remains operator-visible and manual-wake.

## [0.9.6.1] - 2026-08-14

### Fixed

- Accepted the substrate's `clusters` and `chunks_total` in cluster staleness
  telemetry. Recall no longer refuses with `unknown field chunks_total` once
  clusters exist.
- Normalized cluster resonance at the substrate boundary: activation is clamped
  to the wire's `[0, 1]` unit-fraction contract instead of `[-1, 1]`, and a null
  cluster label serializes as an empty string instead of refusing the result.

## [0.9.6] - 2026-08-14

### Added

- Added a durable Godot effects laboratory: four source-labelled alchemical
  treatments, pinned Juicee `1.4.2` orchestration, overlap/cancel/restore
  behavior, accessibility controls, responsive layout, and live renderer
  instrumentation. Decorative output carries no Host authority.

### Changed

- Wired the remaining Godot shell actions (S07, S08, S09) to live Host commands
  and removed their dead placeholder routes. Every visible GUI action now
  performs its real operation or states its absent contract.

- Reframed the Godot shell around the product contract: left room/session
  navigation, center active chat, and right contextual inspection. S01 now
  declares the absent Host chat contract instead of presenting its resume card
  as the final center.
- Added wide, compact, and narrow layout classes without changing the `0.9.5`
  version. Sidebars and nonessential chrome collapse around the center, Recall
  columns and state grids adapt, and action rows wrap.
- Replaced grayscale 2× font rasterization with Godot LCD antialiasing, normal
  hinting, automatic subpixel placement, and native/default oversampling for
  small desktop UI text.
- Consolidated the complete Git repository under `C:\Projects\the-athanor` and
  placed the Godot client under `gui/`. The obsolete Obsidian copy and nested
  `clients/godot` project no longer exist.
- Disabled VSync for every Godot game window. Frame rate remains uncapped unless
  an explicit measurement or operator-selected limiter is applied.
- Restored the archive’s flat grouped S01–S14 navigation rail instead of adding
  another hierarchy. Reusable nested pane technology remains where the reference
  calls for it: Preferences and its Appearance, Accessibility, and Connection
  subpanes, with focus restoration and Escape grammar.
- Matched the standalone archive shell geometry: 15.25 rem left rail, 20 rem
  right contextual panel, center instrument, identity/room stack in the left
  rail, contextual evidence cards on the right, and the compact bottom bar.
  Context/navigation become exclusive drawers only below their docked widths.
- Changed the default window to the archive comparison viewport, 1440×900, so
  launch opens directly in the complete three-column desktop composition.
- Recovered the exact S01–S14/R01 inventory from `The Athanor Design Restart.zip`.
  Screen headers now use only the archive’s enabled `OrnamentFrame` rule:
  `corners={false}`, `sigils={false}`, exact divider flourish, bar, and mirror.
- Included the new `gui/navigation` runtime resources in native release staging.

### Fixed

- Stopped the OMP adapter from deleting injected replaceable context (Recall
  working set, Striatum lessons, nudges) out of historical turns on refresh.
  Replaceable additions now anchor only at the current turn, the turn-addition
  memo is an access-touched LRU of 128 sessions, and a durable per-room shelf
  (`.omp/runtime/turn-additions/<hash>.json`) replays byte-identical context
  across adapter restarts. Ordinary turns and restarts now keep their prompt
  cache instead of missing on every message.
- Restored the `recall` organ against legacy stored `pointer_files` shapes. The
  substrate now normalizes them at its boundary instead of refusing the entire
  recall with `unknown field note`.
- Accepted the substrate's `cluster_id` in cluster resonance profile entries.
  Recall no longer refuses with `unknown field cluster_id` once memory clusters
  exist; unknown fields elsewhere remain refused.
- Removed invented box-drawing corners and the inferred four-corner side-panel
  treatment. The GUI no longer fills gaps in the extracted design with new
  ornament vocabulary.

- Moved S01, S02, and S03 under one center vertical `ScrollContainer`, removed
  the nested routing scroller, enabled focus-follow scrolling, and allowed long
  Paper Boat receipts to wrap at narrow widths.
- Validate Context Host analyses where they enter the OMP adapter. A missing
  query route now reports one precise Context Host degradation and skips
  automatic Recall instead of emitting a second misleading Recall Policy error.

## [0.9.5] - 2026-08-13

### Added

- Established the Chargebook as a canonical House practice and shipped the OMP starter room with an always-loaded default covering positive credits, zero-cost presence, behavioral charges, and operation costs.
- Added the third functional Godot operator screen: authenticated, read-only
  worker-lane and advisor status from the existing Host routing contract, with
  exact event/sequence receipts and no dispatch capability.

### Changed
- Sharpened native Godot text by disabling viewport stretch scaling, enabling
  high-DPI rendering, and importing bundled fonts with normal hinting,
  automatic subpixel placement, and 2× oversampling.
- Cut all operator-visible Godot copy and client-side diagnostics to English as
  the single source language until a deliberate localization pipeline exists.

- Kept the product on the `0.9.x` late-beta line after the premature
  `1.0.0-rc.3` label. The proven RC1-RC3 build identities remain below as
  historical artifact evidence; they do not claim that the operator product
  reached 1.0.
- Restored the 1.0 gate around a usable operator control surface, healthy
  continuity organs, clean installation and upgrade/rollback proof, signing,
  and public release evidence.
- Completed the first clean Rust ownership cut for the OMP runtime: prompt
  classification, keyword/process triggers, context-pressure nudges, Recall
  viewport selection and saturation, worker/familiar dispatch construction,
  spellbook validation, and subagent lineage normalization now execute in typed
  Rust behind Athanor Host commands.
- Deleted the root TypeScript behavioral core and stopped packaging `src/*.ts`.
  The OMP extension now retains harness registration, event normalization,
  transport, room-local file access, and bounded presentation rather than a
  second policy implementation.
- Reduced OMP hygiene to two harness-local guards: scratch-shaped writes in
  tracked trees and post-exec nudges for bulk staging or forceful deletion.
- Made the native release builder use the operating-system temporary directory
  when CI-only `RUNNER_TEMP` is absent, allowing local release builds from a
  standard PowerShell session.
- Replaced per-screen Godot WebSockets with one root-owned authenticated Host
  session shared by Recall Policy, Paper Boat receipts, and worker-lane status.
- Wired S07 Familiars, S08 Dispatch builder, and S09 Saúde instruments to existing Host commands. Deleted dead S03–S06, S10–S13, and R01 navigation routes. The status rail now mirrors the authenticated Host binding. The Host defaults an absent `room_dir` to its configured room for `familiar.status` and `routing.dispatch`. Recall command-state and hash labels wrap inside their columns. Dispatch form fields now have usable heights. The navigation contract test now uses the operator map.

### Fixed

- Made Rust Host conversation capture persist the exact private JSONL source
  ledger before GIGA queues an event. GIGA workers now resolve source pointers
  from the room-local runtime instead of the retired legacy home-directory
  ledger, preventing fresh `GigaSourceMissingError` failures after the Rust
  ownership cut.
- Namespaced OMP Host retry identities by command type and the harness session
  manager's stable session ID. Concurrent subagents can now reuse inherited
  message IDs without colliding on different Recall Policy command bodies.
- Made delivery readiness process-owned and deterministic. The long-running
  worker now publishes a fresh atomic ready marker after PostgreSQL and NATS
  connect; the supervisor removes stale markers before spawn instead of
  launching repeated one-shot NATS health clients.
- Drained one-shot delivery NATS clients before process exit, preventing native
  update readiness probes from remaining alive indefinitely.
- Kept durable Recall Policy receipts readable across the snake_case to
  camelCase wire cutover while continuing to serialize the current camelCase
  contract.

## [1.0.0-rc.3] - 2026-08-11

### Fixed

- Staged the root TypeScript core entry and every runtime TypeScript dependency
  required by the installed OMP adapter.
- Added a release-build smoke that executes `loadHouseCore()` through the
  packaged adapter bridge, preventing a loader that registers successfully but
  fails when OMP first resolves the core module.

## [1.0.0-rc.2] - 2026-08-11

### Fixed

- Added one stable Program Files OMP loader that follows `current.json`, loads
  the active adapter and hygiene extension exactly once, and replaces obsolete
  source/version entries without rewriting unrelated OMP configuration.
- Added an ACL-restricted per-user Host client projection. Tokens remain outside
  `config.yml`; room endpoints are selected from the exact OMP room binding.
- Replaced the invented single `local/home` Host with one supervised Host child
  per configured House room, each using an exact vault directory, identity,
  loopback port, and isolated durable state directory.
- Made external-database first installation back up the existing PostgreSQL
  authority before any migration, and restored it on first-install activation
  failure.
- Made the Windows service follow runtime-plan dependency order, reverse it for
  shutdown, and refuse a child that exits before readiness instead of accepting
  an unrelated listener on the same port.
- Routed the Start-menu Godot client through the native manager so Host token,
  room, spirit, and endpoint travel only in child-process environment.

## [1.0.0-rc.1] - 2026-08-10

### Added

- Established this canonical changelog and linked it from the public and grouped
  documentation indexes.
- Implemented the OMP Session Recall Policy slice with persisted `Auto`,
  `Conversation`, `Work`, and `Quiet` modes, visible requested/resolved state,
  work-immediate/conversation-hysteresis resolution, compaction recovery, and
  localhost administrative controls.
- Added `recall_policy` and `kitten_lineage_status` tools.
- Added typed PostgreSQL canon authority with correction history and active-row
  recall semantics.
- Added Rust-owned Vault retrieval, AKASHA lesson/design/entity/document
  behavior, health, migrations, backup/restore, and sole GIGA claim ownership.
- Added transaction-coupled Paper Boat sleep/wake and `boat.ready` outbox
  migration 16.
- Added NATS 2.14.4 JetStream delivery with bounded pointer payloads, durable
  receipts, dead letters, duplicate windows, and restart replay.
- Added the authenticated Athanor Host with persisted snapshot/delta/resync,
  Recall Policy, idempotency, and sanitized receipt projections.
- Added the Godot 4.7.1 Recall Policy and Paper Boat receipt screens.
- Added the native Rust Windows service supervisor, installer, doctor,
  update/rollback, uninstall, explicit purge, pinned dependency assembly, and
  Inno Setup package.

### Changed

- Added Recall Policy resolution, explicit override, isolation, bounded-context,
  and no-op self-contained-turn proofs to the accepted `1.0.0` evidence path.
- Replaced per-turn accumulation of room, routing, Striatum, context-nudge, and
  automatic Recall additions with stable singletons or replaceable working sets.
- Automatic Recall now runs only on eligible lookup/work/recovery boundaries,
  queries bounded stopword-stripped terms, caches same-topic evidence, refreshes
  after bounded new-conversation growth, injects at most two records, and omits
  raw prompts, missing terms, thread neighbors, taxonomy, and cluster resonance.
  Quiet performs no proactive retrieval.
- Automatic evidence identities are now hard-suppressed after their first
  exposure within a compaction epoch instead of merely receiving a ranking
  penalty. Compaction resets the exposure set for legitimate recovery.
- Consolidated behavioral authority into the Rust workspace; the OMP TypeScript
  surface now performs harness registration, bounded presentation, and Rust
  transport rather than owning domain behavior.
- Replaced the two portable Vault/AKASHA package topology with one native Windows
  x64 installer and runtime-selected authority profiles.
- Raised the database schema contract from 14 to 16.

### Fixed

- Repaired real top-level kitten lineage by listening to the aggregated
  `task:subagent:progress` channel and joining progress to lifecycle through
  `parentToolCallId:index`. Live `LineageGreenFour` completed with zero unmatched
  lifecycles, one committed write, and PostgreSQL memory `#3359`.
- Refused zero-row publish-failure updates so a lost outbox lease cannot be
  dead-lettered by the wrong owner.
- Made Host receipt replay use explicit bounded JetStream pull batches and ack
  every accepted, stale, duplicate, foreign, or refused retained message.
- Preserved the Host-configured session binding on bootstrap snapshots so the
  Godot client can authenticate an unbound initial subscription.
- Made delivery integration proof repeat-safe against shared test-broker traffic
  and extension schemas while checking retained JetStream state rather than raw
  core-subscription publish attempts.

## [0.11.0] - 2026-08-10

### Added

- Unified the core, Rust substrate, OMP adapter, installer, updater, release
  workflows, tests, and canonical documentation into one Athanor repository and
  release boundary (`a051640`).
- Added verbatim braided lesson bodies to bounded worker dispatch packets and
  introduced the kitten-lineage adapter surface (`a051640`).
- Added schema 14 lesson thread keys so any matched lesson can retrieve its
  authority-eligible thread mates (`a051640`).

### Changed

- Expanded root scripts to verify the core, Python, Rust substrate, OMP adapter,
  portable bundle, installer, updater, and clean installation from the unified
  workspace (`a051640`).
- Hardened edit-capable dispatch packets around exact targets, bounded quest
  rendering, sanitized objectives, and lineage metadata (`6640807`).

### Historical correction

- `68fcc2d` changed the listener to raw `task:subagent:event`; that channel exists
  but carries `{id,event}`, not the aggregated assignment required by lineage.
  The progress channel was not nonexistent. The Unreleased fix above restores
  the emitted aggregate channel and uses the shared composite task key.

## [0.10.1] - 2026-08-05

### Added

- Added writing-lesson create/update support and clarified Striatum stage
  transitions (`123029c`, `e31ddbd`).
- Added the design-lesson family, governed design-document organs, and the
  accepted design catalogue (`2be39d5`, `4d5bd55`).
- Made Vault retrieval a first-class, database-service-free profile with native
  attributed local-file retrieval (`6413c54`).

### Changed

- Completed the product and repository naming cutover from Solarisael House to
  The Athanor and moved the package from `0.9.0` to `0.10.1` (`0324156`).
- Exposed the complete operational architecture and its ownership boundaries in
  the public documentation (`4df33ff`).
- Extended the accepted runtime direction across incremental safeguards,
  synthesis, the Godot client, companion ecosystems, Origami delivery,
  slop-resistance, and bounded proof/fabrication work (`1fe9b20`, `8bc1b64`,
  `558fe0c`, `f8d42ad`).
- Moved public comparative benchmarks after `1.0.0`; they remain announcement
  evidence rather than a release blocker (`4d5bd55`).

### Fixed

- Preserved writing registers through `remember` instead of dropping the typed
  writing context (`d8fe0ba`).

## [0.9.0] - 2026-08-05

### Added

- Activated Striatum lesson selection from persistent work state (`44cea9d`).

### Changed

- Brought the public retrieval and evidence map up to the `0.9.0` architecture,
  including the verified Rust-cutover boundary (`ae8165c`).

## [0.8.0] - 2026-07-22

### Added

- Added the typed Rust domain and protocol foundation, followed by typed recall,
  lesson, Anamnesis, and cluster-maintenance protocols (`657b692`, `ec1ab78`,
  `c8d9ebe`, `64966f9`, `a622ee6`).
- Added machine-readable protocol diagnostics and hardened the Rust protocol
  contracts (`ccd6818`, `06dffe2`).
- Added GIGA runtime contracts, safe queue maintenance, and event-ID-only
  processing so workers reload exact trusted sources instead of receiving
  unbounded bodies (`29a7c33`, `a34fc98`, `e37af3a`).
- Added durability-aware recall, ordered memory continuity, authority-aware
  thread retrieval, House-scoped durable remembers, familiar dispatch
  contracts, and canonical typed lessons (`7c6bef3`, `949ab80`, `488066e`,
  `277df46`, `fc6a6ed`).

### Changed

- Promoted Rust-first installation and defined the product direction around the
  Vault and AKASHA profiles (`41ae9eb`, `aa9b507`, `1469b02`).
- Reworked the public explanation around agent continuity, attributed evidence,
  current capability, and explicit limits instead of presenting a generic
  memory plugin (`c358031`, `cbf927e`, `1f7813e`).
- Closed ten of eleven GIGA Hippocampus Stage 1 design decisions while keeping
  candidates non-authoritative until review (`4c9a4ac`).

## [0.1.0] - 2026-06-10

### Added

- Preserved the original Solarisael House plugin as the pre-refactor baseline
  (`84f84cb`).
- Added session rites for wake, Anamnesis, durable writing, sleep, and Paper
  Boats, followed by fail-open automatic wake on the first turn
  (`24ed1a3`, `cad2419`).
- Added shared-core trigger routing, per-room context configuration,
  proprioception nudges, Recall taxonomy, memory-as-navigable-space routing,
  cross-room handles, entity-aware Recall, lesson tooling, guarded lesson
  updates, erasure/archival authority, and a retrieval evaluation harness
  (`3fbf1bf`, `217c37d`, `5215a47`, `6dccd74`, `becf237`, `53b20bd`,
  `7c778f4`).
- Added the public House front door, House guides, AI-led adaptive installation,
  Full-profile starter lessons, and the public substrate contract (`9a51395`,
  `9d994a1`, `50a082c`, `18e8645`, `587e321`).

### Changed

- Split the original plugin into canonical core, OpenCode adapter, and OMP
  adapter repositories with shared ownership boundaries (`3996fe4`).
- Centralized Python substrate configuration and exposed a verified core API
  contract (`463ee44`, `d80d78e`).

### Fixed

- Hardened generic-room keys, runtime validation, room isolation, and substrate
  setup while removing personal assumptions from the public core
  (`ce27865`, `b2ab9ca`, `4660f6e`, `b7cd1e7`, `ae8e45b`).
- Redacted private retrieval evidence and stale private verification references
  from public documentation (`442950b`, `4f9d564`).
