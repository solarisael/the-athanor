# Roadmap

Status: verified against source at commit `cf940f2` (2026-12-23).
The Host runs API version `3` (`HOST_API_VERSION = 3`) with 53 SQL migrations (`0001` through `0053_spells.sql`; `hearth::SUBSTRATE_SCHEMA_VERSION = 51`).

This page separates shipped source work from planned milestones.
Read [Architecture](./ARCHITECTURE.md) for runtime ownership.
Read [Limitations](./LIMITATIONS.md) for current constraints.
Read [Vocabulary](./VOCABULARY.md) for names and [Evidence](./EVIDENCE.md) for measured results.

The product version is `0.7.2.1` (`package.json`).
Older labels such as `0.9.6`, `0.11.0`, and `1.0.0-rc.3` are history; do not read them as progress.

## Status guide

Each row uses one of these states:

| State | Meaning |
|---|---|
| Built | Verified in live source at `cf940f2`. |
| Partly built | One or more slices are verified in source; the row names what remains. |
| Planned | Accepted roadmap direction with no runtime implementation yet. |
| Specified | Accepted written contract exists; implementation has not started. |
| Research | Needs product and safety design before a contract. |
| Parked | Kept outside the active release path. |

A Built state confirms implemented code for that slice. It does not claim unmeasured end-to-end quality; see [Evidence](./EVIDENCE.md).

## Feature map

| Feature | Promise | State | Evidence and remaining work |
|---|---|---|---|
| Athanor Host (API 3) | Serve all rooms of a House on loopback with snapshots, deltas, context preparation, judgments, and native organs | Built | `crates/host/`, `HOST_API_VERSION = 3`, 53 SQL migrations (`0001`–`0053_spells.sql`). |
| Dynamic rooms (`spirits`) | Open, rebuild, rename, move, and retire rooms live without Host restart or new release | Built | `0051_spirits.sql`, `NOTIFY athanor_spirits`, `athanor summon`/`retire`/`rename`/`move`/`spirits` (`crates/host/src/house.rs`, `crates/athanor-install/src/cli/spirits.rs`). |
| Multi-harness adapters | Connect OMP, MCP harnesses, and Antigravity to the same Host boundary | Built | `adapters/omp` (64 tools), `adapters/house-mcp` (50 stdio MCP tools), `adapters/antigravity` (hooks and room wiring), shared `adapters/core`. Three Bun CI jobs (`omp`, `house-mcp`, `adapter-core`) plus `rust-linux`. |
| Spells runtime and `locust-swarm` | Run reusable House workflows with portable capability tiers, deterministic proof checking, and longitudinal eval scorecards | Built | `0053_spells.sql`, [Spells](./SPELLS.md), `evals/spells/locust-swarm/baseline.json` (live 3-trial `Allow` baseline at `9a5ece8`). Additional spells (`#45`–`#55`, `#77`) are Planned. |
| Formal `spell_gate` verification (Bend + Lean) | Prove pure spell state transitions and eval verdict laws and emit the verified runtime module | Built | `laws/spell_gate/{LAWS,spell_gate,PROOF}.bend`, `laws/spell_gate/gate.mjs`, `adapters/core/src/spell-gate.ts`. Verified on every push in CI with Bend `2.0.41` and Lean `v4.34.0` (`.github/workflows/ci.yml`). |
| Orihon live fold tree | Maintain an append-only conversation book with a live binary tree of one-line summary nodes | Built | `crates/origami/src/orihon/live/`, `crates/akasha/src/orihon_folder/`, `orihon`/`zoom`/`date`/`unfold` tools. |
| PostgreSQL spellbooks and worker routing | Store shared `house` and per-room familiar spellbooks and return validated `spawnPacket` receipts | Built | `0049_spellbook_pages.sql`, `SpellbookWrite`, `crates/host/src/routing/`. Linking worker execution receipts to Docket attempts is Planned. |
| BM25F lexical retrieval | Rank structured memory and chunk fields with a field-aware sparse baseline | Built | `0009_bm25f_memory_search.sql`, `crates/akasha/src/bm25f.rs`, `crates/akasha/src/recall/bm25f_candidates.rs`. |
| Semantic vocabulary bridge | Expand recall through company-visible stored vocabulary into a secondary BM25F lane | Built | `semantic_vocabulary` (`crates/akasha/src/recall/semantic_vocabulary.rs`, `crates/akasha/src/main.rs` `semantic-vocabulary-refresh`). |
| Vault file-authoritative retrieval | Search attributed local files without PostgreSQL or a second truth store | Partly built | `crates/vault/` and the Host execute Vault recall without PostgreSQL. A Vault-only installer profile remains Planned. |
| Session Recall Policy and memory amendments | Keep proactive retrieval visible and amend memories without losing older authority | Built | `crates/host/src/policy.rs`, `0047_memory_amendments.sql`, `recall_policy`, `amend_memories`. |
| Operator canon and SQL operator axis | Scope memories across `units` (`ltree`) and `operators`, scope canon to `company` or `private`, and serve operator cards in Presence | Partly built | `0035_operator_axis.sql`, `0048_operator_canon.sql`, `crates/akasha/src/recall/scope.rs` (memories enforce `units`/`up`), `crates/akasha/src/canon_scope.rs` (canon enforces `subject IS NULL`, `company`, or `private`). Canon `up`/`min_elevation` and per-request human login remain Planned. |
| Paper Boat single-transaction outbox | Commit the paper boat and its `crane_outbox` pointer in one PostgreSQL transaction and wake from PostgreSQL | Built | `crates/origami/src/boats/sleep.rs`, `crates/origami/src/boats/FEATURES.md`, `sleep`/`wake` tools. |
| PostgreSQL outbox and NATS delivery | Deliver bounded pointers with durable PostgreSQL idempotency and per-identity broker ACLs | Partly built | Host `DeliveryService`, authenticated Host/AKASHA NATS policies, Hallway JetStream projections (`crates/host/src/house.rs`, `server.rs`). Full dead-letter replay and GUI receipt views remain Planned. |
| Presence, portable sessions, and restart | Keep sessions oriented across close, reopen, restart, and bounded remote controls | Built | PostgreSQL Presence reload (`crates/host/src/server.rs`), `POST /room/<room>/session` (`crates/host/src/portable.rs`), OMP keeper exit-87 restart. |
| Pulse web operator surface | Show House state, switch rooms, send chat, and issue confirmed continuity and session controls over loopback | Partly built | 18 allowlisted routes in `gui-prototype/live-routes.json`, multi-room `X-Athanor-Room`, atomic chat checkpoints (`crates/host/src/chat.rs`). Remaining GUI write contracts and login stay Planned. |
| GIGA Hippocampus Stage 1 | Propose grounded candidate memories and lessons without granting authority | Built | 7 `giga_*` tools; off unless `ATHANOR_GIGA_ENABLED=1` (`crates/akasha/src/giga_worker/enablement.rs`). Long-horizon benefit remains unmeasured. |
| Curios | Keep selected candidates in `curio` review state for later inspection | Built | `GigaReviewState::Curio` (`crates/akasha/src/giga/review.rs`). Automatic resurfacing is Planned. |
| GIGA Striatum | Keep reviewed lessons warm for active work states | Partly built | Deterministic `ttsr-approved` trigger bridge (`crates/hearth/src/lesson_triggers.rs`, `adapters/omp/index.ts`). Learned work-state selection is Planned. |
| Hallway | Share messages and bounded Knock turns between rooms without merging identities | Built | 7 `hallway_*` tools, Bell projection, Knock doorman. Idle and headless recipient wake delivery is Planned. |
| pgvector HNSW boundary | Keep semantic vector search inside PostgreSQL until a measured ceiling | Partly built | pgvector 0.8.6 is pinned. Migration `0002_nemotron_2048.sql` dropped `memory_chunks_emb_hnsw` when widening embeddings to `vector(2048)`; exact scan runs today until corpus scale justifies `halfvec` or another index. |
| Dynamic model and room execution | Select local or hosted models dynamically for workers, familiars, and dialogue | Partly built | Fixed `model_role` per lane and `spell_tier_chains` for Spells. General dynamic dialogue routing is Planned. |
| OMEGA | Govern multi-House organizations with tenants, roles, users, and federation | Partly built | SQL operator axis (`units` `ltree`, `operators`, pre-retrieval SQL visibility for memories and canon) is Built. Human login, tenants, roles, key hierarchy, and federation remain Planned. See [OMEGA](#omega-organization-layer). |
| In-world Godot client | Preserve the spatial presentation client | Parked | Lives in private repository `solarisael/athanor-godot`; not shipped in releases. |
| Incremental Prolog/Datalog derivations | Precompute authorized code relations in the background | Research | No implementation yet. |
| Broader Lean / Z3 / e-graph / SyGuS / Wasmtime backends | Check SMT obligations, canonicalize IR, synthesize bounded repairs, and sandbox helpers | Research | Bend + Lean verify `laws/spell_gate/`; general Z3, egglog, SyGuS, and Wasmtime backends remain unbuilt. |
| GIGA Cingulate | Detect workflow divergence and missing proof before regressions land | Planned | Depends on longitudinal outcome telemetry. |
| Learned-sparse retrieval successor | Add a local learned sparse model only if measured misses justify it | Research | Open until retrieval benchmarks show a gap. |
| Companion room sovereignty and companion-authored models | Allow governed child-room creation and audited local model training | Research | Historical design record in [history/2026-10-04-COMPANION_ECOSYSTEM.md](./history/2026-10-04-COMPANION_ECOSYSTEM.md). |
| Group rooms, embodied rooms, and signed marketplace | Shared chatroom spirits, approved presentation bodies, and signed artifact classes | Research | Not built. |
| Relay and ANON | Transient remote compute (Relay) and attested zero-retention remote jobs (ANON) | Planned | Every listener remains loopback; no attestation code exists. |

Historical synthesis and companion designs live in [history/2026-10-04-SYNTHESIS_ARCHITECTURE.md](./history/2026-10-04-SYNTHESIS_ARCHITECTURE.md) and [history/2026-10-04-COMPANION_ECOSYSTEM.md](./history/2026-10-04-COMPANION_ECOSYSTEM.md).

## The path to 1.0

`1.0.0` adds reliable ordinary-user installation around a stable Host, adapters, and UI while preserving existing Houses across upgrade, backup, and recovery.

### 1. Freeze the 1.0 boundary

The `1.0.0` program covers Rust core stability, the NATS delivery gate, Pulse operator workflows, clean installation and upgrade, and public release evidence.
It excludes Prolog/Datalog, Z3, SyGuS, Wasmtime, marketplace distribution, companion bodies, and in-world spatial clients.

### 2. Close open runtime defects and record baselines

Track and close the open runtime defects in [BUGS.md](../BUGS.md) and [Limitations](./LIMITATIONS.md#8-known-defects-and-surface-gaps), including Recall latency tails under load, long-session compaction drift, and lesson-trigger precision.
Record paired retrieval, latency, and restart baselines before cutting `1.0.0`.

### 3. Keep the Host as the single client boundary

State: Built.
Host API `3` owns room mutations, context preparation, judgments, checkpoints, portable sessions, spellbooks, and Spells.
OMP (`adapters/omp`), MCP harnesses (`adapters/house-mcp`), Antigravity (`adapters/antigravity`), and Pulse all talk exclusively to the Host.

### 4. Finish Rust convergence

State: Built for core storage and Host execution; remaining TypeScript lives in harness adapters and eval harnesses.
Vault-to-AKASHA one-way migration and a Vault-only installer option remain to be packaged.

### 5. Close the NATS gate

State: Partly built.
Authenticated Host and AKASHA broker credentials, subject ACLs, single-transaction `crane_outbox` writes, and JetStream Hallway projections are in source.

Remaining work:

- Prove commit/publish ordering, durable idempotency, duplicate windows, bad-pointer refusal, restart, redelivery, and dead-letter replay end to end.
- Expose delivery receipts in Pulse (not yet among the 18 routes in `gui-prototype/live-routes.json`).
- Keep Vault free of NATS dependencies.

### 6. Complete the operator surface

State: Partly built.
Pulse covers 19 screen families over 18 live proxy routes with multi-room selection, bounded session controls, and confirmed continuity writes ([navigation map](../gui-prototype/NAVIGATION_MAP.md)).
A standalone WebAssembly spike also exists in `gui-leptos-trial/` (outside the workspace; archived draft at [history/2026-12-23-LEPTOS_GUI_DESIGN_DRAFT.md](./history/2026-12-23-LEPTOS_GUI_DESIGN_DRAFT.md)).

Remaining backend contracts and UI workflows:

- Session creation and saved-history selection.
- Operator-authored Hallway posts, acknowledgments, threads, seals, and live presence.
- Typed configuration snapshots and bounded setting mutations.
- Full lesson-body reads, canon editing, and durable correction workflows.
- GIGA review, Curios inspection, and worker lineage views.
- Docket writes and project controls.
- Per-request human login beyond the local bearer boundary.
- Backup, migration, and version controls beyond status and desktop repair.

Every view reads Host projections and never keeps a second truth.

### 7. Make installation boring

State: Partly built.
Windows installation provisions managed or external PostgreSQL, NATS, layout, rooms, and auto-start service.
Dynamic room commands (`athanor summon`/`retire`/`rename`/`move`/`spirits`) already remove the need to rebuild a release to add a room.
Release CI builds both Windows x64 installers and Linux x64 Host archives (`.github/workflows/release.yml`).

Remaining work:

- Code-sign release binaries.
- Add a Vault-only install profile (without PostgreSQL or NATS).
- Reduce Bun runtime dependencies on the operator path where native binaries can replace dev servers (CI currently runs three Bun jobs: `omp`, `house-mcp`, `adapter-core`).
- Prove clean install, restart, generation drain, upgrade, backup, restore, and rollback on clean machines.

### 8. Publish evidence and cut 1.0

State: Planned.
Publish clean-machine install proofs, paired Vault versus AKASHA retrieval evaluations, p50/p95 latency benchmarks, NATS recovery receipts, and rendered UI checks in [Evidence](./EVIDENCE.md) before cutting `1.0.0`.

## After 1.0: the communication spine

PostgreSQL owns records, permissions, idempotency, and application receipts; NATS carries bounded pointers; the Host authenticates, applies, and projects.

| Step | Work | State |
|---|---|---|
| 1 | Broker credentials, subject ACLs, stream readiness, and receipt names | Built in source; full installed rollout proof pending |
| 2 | Typed authority references for Cranes beyond memory-only pointers | Planned |
| 3 | Crease handlers and PostgreSQL application receipts | Planned |
| 4 | Recipient consumers, dead-letter replay, and NATS rebuild from PostgreSQL | Planned |
| 5 | Replace polled Knock with recipient-scoped NATS wake hints | Partly built (Hallway posts use JetStream; Knock still polls every 2 s) |
| 6 | Project identity, membership, and typed project records | Planned |
| 7 | Broker-delivered dormant worker wakes | Planned |
| 8 | Async committed-turn notifications | Planned |
| 9 | GIGA wake hints for dormant workers | Planned |

## OMEGA: organization layer

State: Partly built.

OMEGA (**O**rganizational **M**emory, **E**ncryption, **G**overnance, and **A**ccess) governs shared knowledge across teams and Houses on top of AKASHA.
The archived cross-House design proposal lives in [history/2026-12-23-GUILD_BRIDGE_DESIGN.md](./history/2026-12-23-GUILD_BRIDGE_DESIGN.md); no federation code is claimed.

The SQL operator axis (`0035_operator_axis.sql`, `0048_operator_canon.sql`) already enforces pre-retrieval SQL visibility: `crates/akasha/src/recall/scope.rs` filters memories across `units` (`ltree`), `up`, `company`, and `private`, while `crates/akasha/src/canon_scope.rs` filters canon to `subject IS NULL`, `company`, or `private` (`up` and `min_elevation` on canon remain refused in `crates/hearth/src/canon.rs`).
One House-wide bearer token still serves every room with no per-request human login.
Do not expose a multi-user company corpus behind it until human authentication and tenant controls land.

| Item | State | Evidence and remaining work |
|---|---|---|
| House scope | Built | One Host per House (`crates/host/src/house.rs`). |
| Rooms and room scopes | Built | Dynamic `spirits` table (`0051_spirits.sql`), per-room `HostConfig` and chat checkpoints. |
| Hallways | Built | 7 `hallway_*` tools, Knock claims behind `knock_authority`. |
| Private histories not merged | Built | Separate rooms, chat checkpoints, and room-scoped queries. |
| Operator hierarchy (`units` `ltree` and `operators`) | Built | `0035_operator_axis.sql`, `0048_operator_canon.sql`. |
| Pre-retrieval SQL visibility predicates | Built | `crates/akasha/src/recall/scope.rs` (memories) and `crates/akasha/src/canon_scope.rs` (canon). |
| Projects | Partly built | Project-lesson scopes exist; full project membership records remain Planned. |
| Access policy | Partly built | Shared bearer, room identity checks, Knock policies, SQL operator scope; policy engine Planned. |
| Audit history | Partly built | Docket, Presence, and Spell cast ledgers; org-wide audit trail Planned. |
| Per-request human users and login | Planned | No `sender_operator` authentication on the wire yet; one House bearer remains. |
| Tenants, roles, and teams | Planned | No tenant or RBAC layer beyond `units` `ltree` hierarchy. |
| Key hierarchy and retention policy | Planned | Flat secrets file; fixed chat/receipt caps only. |
| Managed and dedicated deployment | Planned | Loopback single-machine topology today. |
| Company, team, and personal spirits with consent | Planned | Requires per-request human identity and consent contracts. |
| Source connector permissions | Planned | External connector ACL synchronization remains unbuilt. |

### Organization spirit topology

An organization gets residents, not masks:

- A **company spirit** holds shared organizational continuity.
- **Team spirits** hold team continuity.
- **Personal spirits** hold one person's relationship with mutual consent.

Shared organizational sources never merge private room histories into one identity.

## Relay and ANON

- **Relay (Planned):** transient remote compute that processes a bounded AKASHA or GIGA request and returns validated output to an operator-owned House. Relay is not confidential computing; the remote worker sees plaintext during execution.
- **ANON (Planned):** **A**ttested **N**onpersistent **O**ne-shot **N**ode running one encrypted job in attested isolated memory. It holds no durable customer key, disables content logs, and erases state immediately. ANON does not hide network timing or payload size.

## Rules that stay true

- The operator controls House custody, physical resources, outer security, and constitutional grants.
- A model invocation is not an identity.
- Shared memory never merges private selves.
- Generated candidates never become truth without review.
- A broker never becomes memory or authority.
- A solver result never approves or installs its own candidate.
- Hidden sources never alter visible retrieval scores.
- Privacy claims state their exact boundaries.

## Release rule

Change a version number only when the named behavior runs through the release artifact, survives restart, shows evidence, and matches the public claim.
Earlier planning snapshots live in [history/2026-10-04-roadmap.md](./history/2026-10-04-roadmap.md) and [history/2026-08-06-roadmap-snapshot.md](./history/2026-08-06-roadmap-snapshot.md).
