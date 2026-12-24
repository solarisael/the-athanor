# The Athanor Evidence

The Athanor states implemented behavior directly and measures contracts whose quality depends on scale, ranking, latency, or environment.

This document is the canonical public evidence index.
It separates verified behavior, measured results, evaluation boundaries, and future proof work.

## Evidence rules

Every published evaluation names:

- the exact contract under test;
- the fixture or corpus;
- how queries or trials were constructed;
- sample size;
- storage profile and relevant configuration;
- hardware when performance is measured;
- the scoring rule;
- the result;
- the evaluation boundary;
- the date;
- a sanitized artifact.

Private prompts, memory titles, source paths, excerpts, entities, threads, and raw telemetry never enter public artifacts.

## Current-generation proofs (`cf940f2`)

These proofs run against the current Host API `3` and 53-migration (`0001`–`0053_spells.sql`) generation.

### Spells `locust-swarm` live 3-trial baseline — 2026-12-21

- **Contract:** Spell evaluation ratchet and cast reliability for `locust-swarm` ([Spells](./SPELLS.md)).
- **Artifact:** `evals/spells/locust-swarm/baseline.json` (clean commit `9a5ece8`, eval ID `locust-swarm-1797897424004-iztw55`).
- **Setup:** Live 3-trial OMP run under per-trial opaque fixture staging covering 6 planted positives, 3 clean decoys, and a binary fault case.
- **Result (`Allow`):**

| Metric | Observed result | Ratchet bound |
|---|---|---|
| Mean and minimum recall | `10000` bp (6/6 positives) | `>= 8333` bp |
| False findings | `0` across 3 clean decoys | `<= 0` |
| Bounces | `0` | `<= max_bounces` |
| Hard laws (fidelity, coverage, fallback) | `10000` bp (`100%`) | `10000` bp |
| Binary fault handling | Placed cleanly in `notCovered` | Required |

- **Boundary:** The public fixture pack is a regression smoke suite rather than a blind recall benchmark. It proves end-to-end live execution, proof checking, and zero false positives on the seeded pack, not recall on unseen repositories.

### Formal `spell_gate` verification in CI (Bend 2.0.41 + Lean v4.34.0)

- **Contract:** Pure spell state transitions and eval verdict laws in `laws/spell_gate/` hold mathematically and match the emitted JavaScript module executed at runtime.
- **Artifact:** `.github/workflows/ci.yml` (`bend-laws` job), `laws/spell_gate/{LAWS,spell_gate,PROOF}.bend`, `laws/spell_gate/gate.mjs`.
- **Checks run on every push and pull request:**
  1. Download pinned Bend `2.0.41` (SHA-256 verified) and Lean `v4.34.0` (cached by version).
  2. Run `bend laws/spell_gate/PROOF.bend --check-only` and `bend laws/spell_gate/PROOF.bend --verdict` (independent kernel verification).
  3. Emit `laws/spell_gate/spell_gate.bend` to a temporary file and run `diff -u` against committed `laws/spell_gate/gate.mjs` to prove zero drift between proved source and runtime code.
- **Boundary:** Formal proofs cover the pure reducer and verdict laws. I/O boundaries and host-edge validation remain covered by TypeScript and Rust test suites.

### Multi-harness and Linux CI suites

Every push and pull request executes eight CI jobs in `.github/workflows/ci.yml`:

| CI job | Runner | Scope verified |
|---|---|---|
| `rust` | `windows-latest` | Release substrate build (`cargo build --release --locked -p akasha`) and full workspace tests (`cargo test --workspace --locked`) |
| `rust-linux` | `ubuntu-24.04` | Headless Rust workspace tests (`cargo test --locked --workspace --exclude athanor-pulse`) |
| `installer-contract` | `windows-latest` | `installer/native-release-contract.test.ps1` and `installer/omp-adapter-component.test.ps1` |
| `omp` | `windows-latest` | OMP adapter contract suite (`bun run test:omp`) with live Postgres credentials cleared |
| `house-mcp` | `ubuntu-latest` | House MCP unit tests (`adapters/house-mcp`) |
| `adapter-core` | `ubuntu-latest` | `adapters/core` unit tests, `adapters/antigravity` unit tests, `evals/tests/spell-eval.test.ts`, and `locust-swarm` dry-run |
| `bend-laws` | `ubuntu-latest` | Pinned Bend `2.0.41` + Lean `v4.34.0` proof checks and `gate.mjs` emission diff |
| `pages` | `ubuntu-latest` | `node --test scripts/build-pages.test.mjs` and `npm run build:pages` |

**Boundary:** Environment-gated PostgreSQL and NATS integration tests stay `#[ignore]` in standard CI and run separately against isolated fixtures.

## Historical baseline proofs (October 2026)

The records below are pre-Host-API-3, pre-schema-51 historical baselines from October 2026.
Earlier records from 2026-07-22 to 2026-09-07 live in [history/2026-10-04-evidence-records.md](./history/2026-10-04-evidence-records.md).
Each record keeps its own date and scope; treat them as historical baselines, not current release claims.

### Familiar role lesson delivery — 2026-10-14 (historical baseline)

Scope: Windows x64, isolated PostgreSQL 18.4 cluster, migration `0034`, temporary lesson table.

| Check | Observed result |
|---|---|
| Hearth and Host lifecycle tests | 22 pass. |
| PostgreSQL lifecycle tests | 6 pass, including real lesson queries and transactional refusal. |
| Full OMP adapter suite | 195 pass. |
| Native startup smoke | All 16 named familiars received exact lesson bodies on open and resume. |
| Older opener | All 16 names refused an open without the lesson capability declaration. |
| Incomplete lesson | A blank required body refused resume. |
| Context smoke | Earlier handoffs and resume messages survived removal of stale lesson messages. |
| Long bodies and limits | Contract tests preserved complete bodies and refused deliveries above 65,536 UTF-8 bytes. |

Boundary: isolated source verification only; did not prove an installed OMP child.

### Shared spellbook and multi-pass Recall — 2026-10-12 (historical baseline)

Scope: Windows x64, schema `35`, disposable PostgreSQL database, synthetic records and spellbook files.

| Contract | Observed result |
|---|---|
| Lexical noise | Subject replaced filler decoy as first result (content-term coverage 1.0). |
| Real embedding path | Ollama indexed synthetic records; Recall returned subject first and zero coverage for decoy. |
| Below-floor retry | Binary made two embedding requests and attributed the subject pass. |
| Original semantic hit | Binary made one embedding request without retry. |
| Failed retry | Preserved lexical subject and reported retry failure. |
| Empty vector corpus | Made no second embedding request. |
| Exact references | Returned requested record without embedding. |
| Canon names | Preserved exact names that also appeared in filler vocabulary. |
| Whole-entry overlay | Inherited shared keys and replaced matching room familiar whole. |
| Empty overrides and explicit null | Cleared inherited lists on empty override; refused null room guide. |
| Refusals | Rejected malformed shared files and foreign room directories. |
| Guide delivery | Prepared context carried repository starter guide or room override. |

Boundary: synthetic deterministic vectors proved request limits and fallback, not general embedding quality. Five PostgreSQL Recall cases and 190 adapter tests passed.

### Host-owned adapter boundary — 2026-10-06 (historical baseline)

Scope: Windows x64, PostgreSQL 18.4, schema `32`, Host API `2`, NATS 2.14.4, OMP 18.6.1. Vault ran without a database; AKASHA ran against an isolated PostgreSQL instance.

| Contract | Observed result |
|---|---|
| Room mutations | Concurrent room and policy writes preserved both updates, unknown fields, and manual spirit body. |
| Directive authority | Generated input could not apply operator directives; invalid names received refusals. |
| Context replay and settlement | Replay returned identical bytes and pending settlement; acknowledged contracts stayed acknowledged. |
| Identity changes | Rotated frame, preserved `agentName`, and refused settlement of retired contracts. |
| Vault | Host performed file retrieval without PostgreSQL. |
| AKASHA and backup | Native writes produced durable rows and valid `pg_restore --list` dumps with matching SHA-256. |
| GIGA and lifecycle | Native enablement controlled worker lifetime; lifecycle bounded chat work, Knock deadlines, and boat margin. |
| Provider execution | Real TypeSafe calls returned mode, verdict, and rerank; secret-shaped packets received refusals. |
| OMP and broker | Real OMP received native Presence; real NATS accepted Host Hallway publication and kept auth refusals. |
| Packaging | Native release and adapter component contract tests passed; loader refused incompatible Host API. |

Boundary: OMP probe stopped before the primary model reply, and backup check did not include restore. Full workspace tests, 92 Host tests, 21 JSONL binary tests, and 153 adapter tests passed.

### Windows defect repairs — 2026-10-05 (historical baseline)

Scope: Windows x64 Host, NATS 2.14.4, isolated PostgreSQL at schema `32`, synthetic records.

| Contract | Observed result |
|---|---|
| Broker authentication and ACLs | Refused anonymous and wrong-password clients; separated Host and AKASHA subject permissions. |
| Broker restart | Host reconnected, recreated receipt consumer, and stayed healthy after retired clients closed. |
| Chat restart and write failure | Retained messages, drafts, sequence, and retry identity across process restarts; rolled back failed writes. |
| Filesystem and memory scope | Refused foreign directories and foreign memory filters or IDs. |
| Optional broker failure | Preserved native Recall and committed Hallway posts without broker credentials. |
| Knock inheritance | Accepted omitted root parent, inherited 6-turn child budget, and refused conflicting budgets. |

Boundary: isolated fixture proofs passed (280 adapter tests, 1 broker test, 3 timeline tests, 3 Recall tests, 1 Presence test).
They did not prove an installed upgrade or complete OMP lifecycle.

## Next public evidence

The public proof program for release `0.7.2.1` (`package.json`) expands in this order.

### Restart continuity

**Contract:** A fresh harness session in the same room recovers room identity and a distinctive continuity anchor from documented room state.

Publish host and harness version, clean-session steps, scenario count, recovered room and source, and sanitized failure groups.

### Paraphrase and entity recall

**Contract:** Queries that do not copy a title still retrieve the target memory through semantic, lexical, entity, date, or thread evidence.

Report each query class separately instead of merging exact-title and paraphrase scores.

### Correction authority

**Contract:** After a newer claim supersedes or amends an older claim, ordinary recall selects current state while keeping older rows recoverable as history.

Measure current selection, stale suppression, and historical recovery independently.

### Room and operator isolation

**Contract:** A room-scoped or operator-scoped query never surfaces private evidence outside its authorized scope.

Verify authorization filtering before measuring ranking quality.

### Recall latency

**Contract:** Explicit and automatic retrieval stay responsive at declared corpus sizes.

Publish p50 and p95 latency with memory/chunk counts, database and index state, embedding model and endpoint, hardware, cold versus warm state, and query lane mix.

### End-to-end task efficiency

**Contract:** Across identical models, harnesses, tasks, and rubrics, an Athanor run reduces rediscovery, authority mistakes, or user corrections enough to justify its context cost.

Publish paired baseline and Athanor runs with token counts, context size, latency, tool calls before first correct action, authority mistakes, and task outcomes.
Separate short isolated tasks from long-horizon continuity work.
Until this experiment runs, The Athanor claims bounded attributed retrieval and continuity, not proven net token savings.

### Clean-machine installation

**Contract:** An agent installs the supported topology on a clean Windows x64 machine and creates the first room.
It then connects OMP, passes `athanor doctor`, recovers continuity after restart, and completes the AKASHA lifecycle.

Report elevation prompts, restarts, elapsed time, and every failed prerequisite.

### Migration, backup, and recovery

**Contract:** An upgrade preserves rooms, memories, lessons, authority state, and lifecycle behavior.
An AKASHA migration requires a fresh PGDMP backup receipt, and a documented backup restores cleanly on a fresh environment.

No `--migrate-legacy` CLI flag exists.
Runtime and room CLI modes are Host (no arguments), `status`, `start`, `keeper`, `chat`, `summon`, `retire`, `rename`, `move`, `spirits`, `launch-session`, `service`, and `help` (`crates/athanor-install/src/cli/mod.rs`).
Install modes are `doctor`, `deploy`, `install`, `update`, `install-omp-adapter`, `rollback-omp-adapter`, `rollback`, `uninstall`, and `purge` (`crates/athanor-install/src/cli/manage.rs`).
Legacy trees enter once through `import_legacy_once` (`crates/athanor-install/src/installer.rs:400,1507`).

### Final-answer grounding

**Contract:** When retrieved evidence is relevant, final answers cite current authority and avoid unsupported claims.
This requires a validated judge or human-reviewed rubric.

## Evidence boundaries

These never qualify as public product-quality claims:

- aggregates from unvalidated judges;
- mocked tool results;
- configured files without observed execution;
- embeddings without retrieval measurements;
- model testimony about hidden influences;
- private anecdotes without reproducible contracts.

House separates ground-truthable telemetry (injected context, selected sources, rankings, receipts) from model testimony.

## Contributing evidence

Submit a precise contract, sanitized reproducible fixture, release version and storage profile, environment details, raw sanitized results, and a bounded interpretation.
Open evidence issues in [solarisael/the-athanor](https://github.com/solarisael/the-athanor) and name the process from [the process table](./ARCHITECTURE.md#2-processes-on-one-machine).
