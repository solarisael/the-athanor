# The concept map

Every explanation of The Athanor walks the same graph. Only the zoom level
changes; the rules underneath stay the same.

> Models are temporary. Rooms, decisions, lessons, and sources should not be.
> The Athanor gives AI tools bounded, attributed access to real project
> knowledge—and, when you want it, a governed continuity house that survives
> closed terminals and swapped model bodies.

## One system, any depth

```mermaid
flowchart TB
    ATH[The Athanor] --> CORE[Core contracts]
    ATH --> HOUSE[House]
    HOUSE --> ROOM[Rooms]
    CORE --> RET[Retrieval]
    CORE --> CONT[Continuity]
    CORE --> ROUTE[Worker routing]
    RET --> VAULT[Vault]
    RET --> AKASHA[AKASHA]
    VAULT --> FILES[Attributed project files]
    AKASHA --> AUTH[Typed PostgreSQL authority]
    AUTH --> CANON[Canon]
    AUTH --> MEMORY[Memory and lessons]
    AKASHA --> GIGA[GIGA]
    GIGA --> HIP[Hippocampus Stage 1]
    GIGA --> STR[Striatum process-lesson slice]
    HIP --> CAND[Non-authoritative candidates]
    CONT --> BOAT[Paper Boats]
    ROUTE --> LANES[Worker lanes and familiars]
```

<p class="diagram-caption">
Three core contracts—retrieval, continuity, and worker routing—sit inside one
House with bounded rooms. Retrieval has a light path through plain files and a
governed path through typed PostgreSQL authority. GIGA sits above storage and
produces candidates; generation alone never creates truth.
</p>

## Core concepts at a glance

For exact definitions and code references, read [Vocabulary](./VOCABULARY.md).

- **The Athanor** is the platform and runtime architecture. Windows x64 with OMP is the bundled installer target. Linux x64 Host archives build in release CI, and `adapters/house-mcp`, `adapters/antigravity`, and `adapters/core` connect other harnesses to the same Host.
- **House and rooms.** One House is one continuity domain served by one loopback Host process. Rooms isolate identities, relationships, and context inside the House. Active rooms live in PostgreSQL table `spirits` and open, rebuild, or close live through `athanor summon`, `retire`, `rename`, `move`, and `spirits`.
- **Vault and AKASHA.** Vault searches local Markdown, JSON, JSONL, and text files with attributed excerpts and runs without PostgreSQL inside the Host. AKASHA adds PostgreSQL 18.4-2, `pgvector` 0.8.6, canon, memories, memory amendments, typed lessons, SQL operator visibility, and hybrid BM25F plus semantic retrieval.
- **Canon, memory, lessons, and GIGA.** Canon holds current authoritative facts and outranks loose memory. Memories carry durable provenance, and typed lessons (coding, project, writing, design, audio) keep reusable rules. GIGA (off unless `ATHANOR_GIGA_ENABLED=1`) proposes grounded candidates that never become truth without review.
- **Organs and Spells.** Organs are named House tools: OMP registers 64 tools (63 via `registerSolarisaelTools` plus `worker_notebook`), and `adapters/house-mcp` exposes 50 over stdio MCP. Families cover memory, amendments, lessons, canon, continuity, paper boats, Anamnesis, routing, design docs, and GIGA. They also cover Hallways, Docket, Orihon, Spells, portable sessions, and home resources. Spells are reusable workflows checked by deterministic proof checkers and a formal Bend/Lean gatekeeper ([Spells](./SPELLS.md)).
- **Paper Boats.** A paper boat is a compact handoff letter. `sleep` commits the boat and its outbox pointer in one transaction, and `wake` catches it in the next session.

## The short path for project work

Project work begins with a concrete problem:

> Your AI tool only works with the context it has. The Athanor searches one or
> more project corpora, returns relevant passages with exact sources, and keeps
> important decisions when you enable durable memory.

The path stays short:

```mermaid
flowchart LR
    PROJECTS[Your projects] --> V[Vault]
    QUESTION[Your task] --> V
    V --> SOURCES[Relevant excerpts and sources]
    SOURCES --> TOOL[Your AI work tool]
    TOOL --> RESULT[Work you can inspect]
```

<p class="diagram-caption">
Your projects and question go into Vault. Bounded excerpts come back with their
sources, the tool does the work, and every claim remains inspectable.
</p>

AKASHA enters only when work needs durable typed decisions, semantic recall,
lessons, chronology, or a governed archive. Vault itself runs without PostgreSQL
inside the Host, while the Windows installer bundles PostgreSQL and NATS for the
full AKASHA profile.

## For work

You should not explain your project again every morning.
A House preserves decisions, conventions, lessons, corrections, and handoffs across closed sessions and model changes.

A normal session follows four steps:

```text
enter the room → work → remember what matters → leave a paper boat
```

- `recall` retrieves prior evidence through the Host.
- `remember` stores durable events, decisions, or lessons; `amend_memories` links corrections without erasing older rows.
- `sleep` commits a compact handoff letter for the next session.
- `wake` catches the latest handoff.

All House tools require a running Host; see [Limitations](./LIMITATIONS.md#7-doors-that-need-the-host).
Read [Usage](../USAGE.md) for daily commands and [Evidence](./EVIDENCE.md) for measured results.

## For companions

A companion that forgets you at every restart is not a companion.
The room keeps continuity; the model is a replaceable body.

What works today:

- `recall`, `remember`, `sleep`, and `wake` carry memory and handoffs across sessions and model bodies.
- Memories and lessons live in separate stores (coding, project, writing, design, and audio lessons).
- Presence sessions reload from PostgreSQL when the Host starts.
- Bounded chat messages and live drafts persist atomically to `chat.json` and `chat-drafts.json` and survive Host restarts (`crates/host/src/chat.rs`).
- Active rooms update live through `athanor summon`, `retire`, `rename`, `move`, and `spirits` without restarting the Host.

What remains planned, not shipped:

- companions creating and governing child rooms;
- embodied presentation packages;
- companion-started local model training under audited policy;
- a signed marketplace separating personality seeds, presentation packages, models, and skills.

See the [Roadmap feature map](./ROADMAP.md#feature-map) and the [Identity Guide](../IDENTITY_GUIDE.md).

## The architectural path

The core architectural distinction is simple:

> The Athanor separates model judgment from continuity, retrieval, authority,
> provenance, and repeated deterministic cognition. The active model is a
> replaceable body operating inside those contracts, not the database of truth.

That architecture has five parts:

1. Vault provides attributed retrieval from local files.
2. AKASHA provides typed PostgreSQL authority and hybrid retrieval.
3. Canon, memory, lessons, candidates, and counsel hold distinct authority levels.
4. GIGA proposes candidates; authorized operations decide what becomes durable.
5. Repeated cognitive work moves into deterministic organs and verified Spells rather than repeated prompt prose.

Continue with [For latent-space explorers](./FOR_EXPLORERS.md).

## The operational traversal

```text
Need current project facts?
  → recall through Vault or AKASHA
  → preserve source, heading or record, authority, and selection reasons

Need durable continuity?
  → remember through the authorized store
  → make the body stand alone; source paths are provenance, not substance

Need reusable practice?
  → query typed lessons before risky work
  → respect project, family, stage, register, and scope eligibility

Need candidate review?
  → treat GIGA output as a proposal
  → review and promote explicitly; never cite a candidate as authority

Need repeatable workflows or delegation?
  → run a verified Spell or resolve a bounded familiar lane
  → inspect proof receipts; deterministic checks guard delivery
```

Read [Usage](../USAGE.md) for tool names and [Architecture](./ARCHITECTURE.md) for ownership boundaries.

## Thirty seconds

> Your AI forgets everything between sessions, and dumping raw transcripts or
> vector hits into a prompt cannot tell a live rule from an old mistake. The
> Athanor builds the house around the model: Vault searches local files with
> exact attribution, and AKASHA adds PostgreSQL authority for canon, memories,
> amendments, typed lessons, verified Spells, and reviewed GIGA candidates. Swap
> the model whenever you want—the room and its trail stay intact.

## Two minutes

> Most AI tools either forget between sessions or dump raw transcripts and
> vector hits into a prompt. That surfaces text, but it cannot separate current
> truth from stale memory or unreviewed suggestions.
>
> The Athanor supplies that missing structure. Vault searches local project
> files and returns bounded excerpts with source attribution. AKASHA adds
> PostgreSQL authority, typed memories and lessons, hybrid BM25F and semantic
> retrieval, corrections and amendments, SQL operator scoping, verified Spells,
> and GIGA workers whose proposals stay non-authoritative until reviewed.
>
> One House Host serves every active room on loopback and keeps identities
> separate. Deterministic organs handle retrieval, validation, lifecycle, and
> routing so models spend judgment on ambiguity and novel work. Windows x64
> with OMP is the bundled installer release target, Linux x64 Host archives
> build in release CI, and `adapters/house-mcp` plus `adapters/antigravity`
> connect non-OMP harnesses. Pulse serves a multi-room web operator surface over
> loopback proxies; see [Architecture](./ARCHITECTURE.md#6-pulse-and-ui-surfaces)
> for proxy routes and [Roadmap](./ROADMAP.md) for planned surfaces.

## What The Athanor is not

The Athanor is not:

- merely a chatbot memory plugin;
- a vector database with mythology around it;
- a multi-agent framework built mainly to spawn agents;
- a claim that a model process has metaphysical personal continuity;
- a complete multi-tenant enterprise login platform today;
- a privacy layer that hides sent prompts from hosted model providers;
- a finished native cross-platform desktop application;
- a system where GIGA candidates, loose memories, or Anamnesis counsel become canon automatically.

Keep these distinctions sharp:

| Keep distinct | Why |
|---|---|
| Vault / AKASHA | File authority and typed database authority are separate contracts |
| retrieval / truth | Relevance ranking never creates factual authority |
| model body / room identity | A running model is compute, not the continuity record |
| candidate / memory | Generation is not promotion |
| counsel / canon | Useful repetition is not current authoritative fact |
| Paper Boat / complete memory | A handoff bridges sessions; it never replaces the archive |
| Pulse surface / Host authority | Pulse proxies browser requests on loopback; the Host owns state |
| bundled installer / source adapters | Windows + OMP is the installer target; MCP and Antigravity adapters run from source |

## Status language

Use status words precisely:

- **Current:** verified in live source and runtime contracts.
- **Specified:** written contract exists; implementation may not.
- **Planned:** accepted roadmap direction.
- **Research:** investigated idea without a release commitment.

## Recommended reading by question

| Question | Document |
|---|---|
| How do I install the supported release? | [Install](../INSTALL.md) |
| How do I use rooms and organs? | [Usage](../USAGE.md) |
| What do House terms mean? | [Vocabulary](./VOCABULARY.md) |
| How does retrieval work? | [Retrieval](./RETRIEVAL.md) |
| What is authoritative and how do processes connect? | [Architecture](./ARCHITECTURE.md) |
| How do typed lessons work? | [Lessons](./LESSONS.md) |
| How do verified Spells work? | [Spells](./SPELLS.md) |
| What may GIGA write? | [Hippocampus](./HIPPOCAMPUS.md) |
| What is measured and proved? | [Evidence](./EVIDENCE.md) |
| What is unsupported or bounded? | [Limitations](./LIMITATIONS.md) |
| What is planned? | [Roadmap](./ROADMAP.md) |
| Why is the architecture built this way? | [For latent-space explorers](./FOR_EXPLORERS.md) |
