# Vocabulary

Status: current. Verified against source at commit `cf940f2` (2026-12-23).
Each row names the code or contract that defines it.
Planned work lives in [Roadmap](./ROADMAP.md).
Runtime ownership lives in [Architecture](./ARCHITECTURE.md).
The earlier naming record is [history/2026-10-04-PRODUCT_ARCHITECTURE.md](./history/2026-10-04-PRODUCT_ARCHITECTURE.md).

## 1. Naming rules

- A name that a machine compares is a contract. Change it only with a migration that updates every stored copy.
- A name that a human reads is register. Change it freely across one release.
- The formal product brand is **The Athanor**, with the capital article. Do not write bare "Athanor" as the product label.
- An athanor is an alchemical furnace that keeps steady heat through a long transformation. The House keeps identity steady while models change.
- Write **House** for the continuity domain. Write "house" for the ordinary word.
- Do not use "mode" as a generic word. Use profile, capability, layer, route, policy, or custody.
- The website keeps its alchemical stages (Nigredo, Albedo, Citrinitas, Rubedo, Codex) and the names Cinza and Suul. Do not reuse them for profiles, workers, or policies.

## 2. House nouns

| Word | Meaning | Evidence |
|---|---|---|
| The Athanor | The product. It installs, runs, and updates Houses on one machine. | Start menu entry `The Athanor` (`installer/athanor.iss`) |
| House | One continuity domain holding rooms, spirits, memories, lessons, canon, and spells. One Host serves one House. | Shared `house_id`, bearer, `DATABASE_URL`, and NATS (`crates/host/src/house.rs`) |
| room | A bounded continuity workspace marked by `.athanor-room.json`, `active_spirit.md`, or the House state file. The key comes from the marker's `room`, else the lowercase folder name. | `adapters/omp/house-proof/room.ts` |
| spirit | The active room identity in native state. Embodiment does not rename the configured agent. | `crates/host/src/room_state.rs`, `store.rs` |
| spirit record | PostgreSQL table `spirits`, mapping each active room to its spirit and operator. Changes send `NOTIFY athanor_spirits` so the running Host opens, rebuilds, or closes rooms live. | `substrate/migrations/0051_spirits.sql`, `crates/host/src/house.rs` |
| operator | A named person who operates rooms in the House. Tables `units` (`ltree`) and `operators` model organizational position for SQL visibility filtering; per-request person login remains unbuilt. | `substrate/migrations/0035_operator_axis.sql`, `crates/akasha/src/recall/scope.rs`, [Limitations](./LIMITATIONS.md#4-identity) |
| operator canon / operator card | Standing canon facts scoped on the operator axis (`subject`, `scope`, `min_elevation`). The Host selects matching facts into an operator card when a Presence frame opens. | `substrate/migrations/0048_operator_canon.sql`, `crates/akasha/src/canon_scope.rs`, [Retrieval](./RETRIEVAL.md) |
| Host | The `athanor` process that serves every active room of one House on loopback. | `crates/host/src/house.rs` |
| Pulse | The web operator surface (`pulse.exe` or `bun gui-prototype/serve.ts`) on `127.0.0.1:4175`. It selects configured rooms through `X-Athanor-Room` and `POST /local/rooms` across 18 allowlisted routes. | `gui-prototype/serve.ts`, `gui-desktop/src/proxy.rs`, `gui-prototype/live-routes.json` |
| keeper | `athanor keeper` supervises one OMP session for one room. Exit code 87 marks an armed restart. | `crates/omp-keeper/src/keeper.rs` |
| substrate | Native storage and domain execution. The Host calls the Rust libraries directly; `athanor-substrate` serves CLI administration and keeper operations. | `crates/akasha/src/native/`, `crates/host/src/organ/` |
| organs | The House tools a spirit calls. OMP registers 64 tools (63 via `registerSolarisaelTools` plus `worker_notebook`); `house-mcp` exposes 50 over stdio MCP (omitting 13 OMP-only tools). | `adapters/omp/house-proof/tools.ts`, `adapters/omp/house-proof/restart-door.ts`, `adapters/omp/house-proof/worker-lifecycle.ts`, `adapters/house-mcp/src/server.ts` |
| Vault | The file-backed retrieval profile. It scans `.md`, `.markdown`, `.json`, `.jsonl`, and `.txt` roots with BM25F and exact lanes and runs without PostgreSQL in `crates/vault` and the Host. | `crates/vault/src/lib.rs`, `crates/vault/FEATURES.md` |
| AKASHA | The PostgreSQL authority and retrieval profile: canon, memories, amendments, typed lessons, hybrid BM25F plus semantic recall, and GIGA storage. | `crates/akasha/`, PostgreSQL 18.4-2 and pgvector 0.8.6 (`installer/dependencies.json`) |
| memory amendment | A directed edge in `memory_amendments` from an older memory to a newer memory, recording `changed` and `keeps`. It preserves the older row's retrieval authority without archiving it. | `substrate/migrations/0047_memory_amendments.sql`, `amend_memories` |
| GIGA | Optional cognitive layer above AKASHA. Off unless `ATHANOR_GIGA_ENABLED=1`. The Host owns worker lifetime. | `crates/host/src/organ/giga.rs`, `crates/akasha/src/giga_worker/enablement.rs` |
| Hippocampus | The GIGA worker that proposes grounded candidate memories and lessons. Candidates never carry authority until promoted. | `crates/akasha/src/giga/`, [Hippocampus](./HIPPOCAMPUS.md) |
| Curios | Candidate review state (`curio`) keeping selected hunches for later inspection. Automatic resurfacing stays planned. | `crates/akasha/src/giga/review.rs` |
| Striatum | The GIGA slice that keeps reviewed lessons active for a work state through deterministic triggers; learned work-state selection remains planned. | `crates/akasha/`, `adapters/omp/index.ts` |
| paper boat | The compact handoff letter that `sleep` commits with its outbox pointer in one PostgreSQL transaction and `wake` delivers to the next session. | `adapters/omp/house-proof/boat-door.ts`, `crates/origami/src/boats/sleep.rs` |
| Hallway | A shared message surface between rooms that keeps identities and histories separate. | 7 `hallway_*` tools (`adapters/omp/house-proof/tools.ts`), `crates/akasha/src/hallway.rs` |
| Bell | Automatic unread-inbox notice for Hallways, injected as a Host context projection. | `crates/host/src/server/context_session/assembly.rs` |
| Knock | A request for one bounded turn in a peer room, claimed and settled behind `knock_authority`. | `crates/host/src/server.rs`, `adapters/omp/house-proof/knock.ts` |
| Docket | The House quest board: offers, claims, receipts, and evidence. | 5 `quest_*` tools, `crates/akasha/src/docket/mod.rs` |
| Presence | One session frame compiling prompt context, recalled set, operator card, lessons, and directives per turn. | `adapters/omp/house-proof/presence.ts`, `crates/host/src/presence.rs` |
| portable session | Host-owned session attachment and control door (`POST /room/<room>/session`) used by OMP attachments and Pulse session controls. | `crates/host/src/portable.rs` |
| Recall | Retrieval of canon, memories, and chunks under Host-owned proactive policy and SQL operator scope. | `crates/host/src/policy.rs`, `crates/akasha/src/recall/scope.rs` |
| Insula | The House's body sense: events, vitals, traces, spans, and retention. | `crates/host/src/insula.rs` |
| Anamnesis | The Cabinet of counsel drawn from lived repetitions (pillars and cycles). Counsel is never canon. | `anamnesis`, `anamnesis_write`, `crates/akasha/src/anamnesis.rs` |
| spellbook | PostgreSQL table `spellbook_pages`, storing one shared `house` page and per-room overrides for guides and named familiars. | `substrate/migrations/0049_spellbook_pages.sql`, `crates/host/src/routing/spellbook.rs` |
| familiars and lanes | Four worker lanes (`smol-scout`, `smol-executor`, `tester`, `verifier`) bound to named familiars by the effective spellbook. Dispatch returns a packet without spawning workers. | `crates/host/src/routing.rs`, `crates/host/src/routing/dispatch.rs` |
| Spell | A reusable House workflow (map-reduce scanner or stateful workflow) split between Git specs/proofs and PostgreSQL registry, tier chains, cast logs, and eval scorecards. | [Spells](./SPELLS.md), `substrate/migrations/0053_spells.sql`, `spells/` |
| Spell Gatekeeper | Pure Bend 2.0.41 state reducer and verdict prover (`laws/spell_gate/`) verified with Lean v4.34.0 in CI, emitted to `laws/spell_gate/gate.mjs` and wrapped by `adapters/core/src/spell-gate.ts`. | `laws/spell_gate/`, `adapters/core/src/spell-gate.ts`, `.github/workflows/ci.yml` |
| harness | The agent runtime hosting a session (such as OMP, Claude Code, or Antigravity). The Athanor connects as an adapter or MCP server inside it. | [history/2026-12-23-HARNESS_EXTENSION.md](./history/2026-12-23-HARNESS_EXTENSION.md), `crates/athanor-install/src/harness/mod.rs` |
| adapter | Code connecting one harness to the Host: `adapters/omp`, `adapters/house-mcp`, and `adapters/antigravity` over shared `adapters/core`. | [OMP README](../adapters/omp/README.md), [House MCP README](../adapters/house-mcp/README.md), [Core README](../adapters/core/README.md), [Antigravity README](../adapters/antigravity/README.md) |
| Bellows | The House word for an adapter: the connection bringing air to the furnace. Code and folders keep the word `adapter`. | Accepted by the operator on 2026-11-21 (issue #19) |
| Hearth | The pure-domain Rust crate shared across crates with zero I/O. UI documents also use Hearth for the control center. | `crates/hearth/src/lib.rs`, [Architecture](./ARCHITECTURE.md#6-pulse-and-ui-surfaces) |
| Origami | The crate of House message shapes: paper boats, cranes, Hallways, and Orihon. PostgreSQL holds each body. | `crates/origami/src/lib.rs` |
| crane | A pointer-only message routed through PostgreSQL `crane_outbox` and NATS JetStream. | `crates/origami/src/cranes/FEATURES.md` |
| Orihon | The append-only conversation book for each room. It preserves provenance and carries no memory or canon authority. | `crates/origami/src/orihon/FEATURES.md`, `orihon` tool |
| fold | A one-line summary node in the live Orihon binary tree. The deterministic tree lives in `crates/origami/src/orihon/live/`, and `crates/akasha/src/orihon_folder/` builds live folds through Ollama or a hosted OMP gateway. | `crates/origami/src/orihon/live/mod.rs`, `crates/akasha/src/orihon_folder/mod.rs` |
| zoom, date, unfold | Three OMP-only organs over the live Orihon `<chat>` view: `zoom` opens a line, `date` reads its timestamp, and `unfold` expands a fold node into its children or original records. | `adapters/omp/house-proof/tools.ts`, `adapters/house-mcp/src/server.ts` |
| Jev | Remote judgment model `jev-latest` scoring Recall candidates, selecting Recall plans, and classifying turns when a room holds a grant. | `crates/akasha/src/typesafe.rs`, `crates/host/src/judgment.rs` |
| TypeSafe | External provider serving Jev. A judgment sends bounded conversation text to it. | `crates/akasha/src/typesafe.rs` |
| Laya | Loopback judgment provider that a room grant can select instead of TypeSafe. | `crates/host/src/judgment.rs` |
| Nemotron | Local 2048-dimension embedding model (`Nemotron-3-Embed-1B`) served by Ollama. | `crates/akasha/src/config.rs`, `substrate/migrations/0002_nemotron_2048.sql` |
| canon | A typed fact entity in PostgreSQL with state `active`, `superseded`, or `archived`. Corrections supersede prior rows without overwriting them. | `crates/hearth/src/canon.rs` |
| lesson | A durable rule in a typed registry separate from memory. Families: coding, project, writing, design, and audio. | [Lessons](./LESSONS.md), `lessons` tool |
| trigger | A lesson's `condition` (regex) or `ast_condition` (ast-grep pattern), active only when tagged `ttsr-approved`. | `crates/hearth/src/lesson_triggers.rs`, `crates/host/src/server/context_session/lessons.rs` |
| working set | The active Recall result set injected into a session; each refresh replaces earlier sets. | `crates/host/src/server/context_session/recall.rs`, `crates/hearth/src/recall.rs` |
| mode door | Adapter hook appending the resolved Recall mode line per turn (`/magus`, `/paladin`, `/bard`, `/warlock`, `/rogue`, `/warrior`). | `adapters/omp/house-proof/mode-door.ts` |
| boat door | Adapter hook prompting the spirit to call `sleep` before compaction handoff. | `adapters/omp/house-proof/boat-door.ts` |
| kitten, dragonling | The 16 named familiar agents receiving role-scoped lessons on open and resume. | `crates/hearth/src/worker_lifecycle/familiar.rs`, [Lessons](./LESSONS.md) |
| `gu` | A swarm worker whose name begins with `gu-`. | `adapters/omp/house-proof/swarm-delivery/index.ts` |
| quest | A unit of delegated work on the Docket. Activation freezes a draft; claiming requires separate consent. | `substrate/migrations/0023_docket.sql`, `crates/akasha/src/docket/mod.rs` |

## 3. Planned names

These names describe future layers. Do not present their unbuilt parts as shipped. See [Roadmap](./ROADMAP.md).

- **OMEGA** (Organizational Memory, Encryption, Governance, and Access): multi-House organizational governance. The SQL operator axis (`units`, `operators`, pre-retrieval visibility predicates) is built; tenants, per-request human auth, roles, key hierarchy, and cross-House federation remain planned.
- **Relay**: transient remote compute returning validated output to an operator-owned House. Every runtime listener stays loopback today.
- **ANON** (Attested Nonpersistent One-shot Node): attested zero-retention remote execution. No attestation code exists.

## 4. Identifiers in the code

| Identifier | Value | Evidence |
|---|---|---|
| Repository | `solarisael/the-athanor` | `package.json` |
| Release manifest product | `the-athanor` | `crates/athanor-install/src/manifest.rs` |
| Release artifacts | `The-Athanor-<version>-windows-x64.exe` and `The-Athanor-<version>-linux-x64.tar.gz` | `.github/workflows/release.yml` |
| Executable | `athanor` (`athanor.exe` on Windows): Host, `service`, `status`, `start`, `keeper`, `chat`, `summon`, `retire`, `rename`, `move`, `spirits`, `launch-session`, `doctor`, `deploy`, and installer modes | `crates/athanor-install/src/cli/mod.rs` |
| Substrate CLI | `athanor-substrate` (`athanor-substrate.exe` on Windows) | `installer/build-native-release.ps1`, `crates/akasha/src/main.rs` |
| Windows service | `SolarisaelAthanor`, display name `Solarisael Athanor` | `crates/athanor-install/src/layout.rs` |
| Program root (Windows / Linux) | `%ProgramFiles%/Solarisael/Athanor` on Windows; executable folder on Linux | `crates/athanor-install/src/layout.rs` |
| Data root (Windows / Linux) | `%ProgramData%/Solarisael/Athanor` on Windows; `$XDG_STATE_HOME/athanor` (else `$HOME/.local/state/athanor`) on Linux | `crates/athanor-install/src/layout.rs` |
| House id, default | `local` when no config is supplied; reference Houses set their own id in `runtime.json` | `crates/athanor-install/src/installer.rs` |
| Room marker | `.athanor-room.json` overlaid on `<roomsRoot>/house/.athanor-house.json`; `room` is never inherited and `library` names the vault folder of a moved room | `crates/akasha/src/room_marker.rs`, `crates/host/src/store.rs` |
| Environment prefix | `ATHANOR_` for Host, adapter, and runtime settings | `crates/host/src/config.rs`, `adapters/core/src/env.ts` |

Two exceptions to the `ATHANOR_` prefix matter:

- The Host requires unprefixed `DATABASE_URL` (`crates/host/src/house.rs`).
- The Windows service ignores `ATHANOR_PROGRAM_ROOT` and `ATHANOR_DATA_ROOT`; `athanor` and CLI modes honor both when set together (`crates/athanor-install/src/service.rs`, `layout.rs`).

Pulse dev serving also reads `PULSE_ROOM`, `PULSE_PORT`, and `PULSE_HOST_PORT` (`gui-prototype/serve.ts`).

**Solarisael House** names only the reference House, never the product.
The Windows service name and Windows default install roots retain the `Solarisael` token as machine-compared contracts.
See [Installed layout](./ARCHITECTURE.md#7-installed-layout).

## 5. Retired words

Use the word on the right in new text. Historical records keep old words only inside dated history.

| Old word | Use |
|---|---|
| Solarisael House, as the platform name | The Athanor |
| Base, Base House | Vault |
| Full, Full House | AKASHA |
| Giga Mode, Giga House, Giga profile | GIGA |
| akashic write | durable write |
| organizational House | OMEGA |
| transient cloud worker | Relay (planned) |
| zero-retention worker | ANON (planned) |
