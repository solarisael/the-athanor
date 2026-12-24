# The Athanor for latent-space explorers

> Everyone thinks Markdown files are a reliable memory system or skills folders
> are infallible magicks. Then their agents spend context rereading them every
> time they wake up.

This is the adversarial door.

If your application repeatedly asks a stochastic model to rediscover an already
understood transformation, you have confused cognition with machinery. Models
should carry ambiguity, judgment, exploration, taste, disagreement, and
exceptions. Known transformations belong in schemas, scripts, validators,
indexes, database constraints, adapters, and tools.

The Athanor is the furnace that builds those organs around a model without
pretending the model itself is durable identity, memory, provenance, or
institutional truth.

## The short thesis

Most “AI memory” systems stop at storage:

```text
transcript → chunks → embeddings → nearest neighbors → prompt
```

That is useful retrieval. It is not yet a memory authority system.

The missing questions are the important ones:

- Which record is currently authoritative?
- What did it supersede, and what supersedes it now?
- Which room, project, relationship, or organization owns it?
- Was it observed, remembered, inferred, proposed, reviewed, or promoted?
- Which exact source survived the transformation?
- Which behavior has become deterministic enough to stop purchasing again from
  a model?
- Can a different model or provider recover the same bounded state without
  impersonating its predecessor?

The Athanor treats these as architecture, not prompt etiquette.

## A pressure vessel in model space

Models are replaceable engines moving through a latent sea. A House is a
sovereign pressure vessel: the bounded continuity, authority, retrieval, and
relationship domain that survives replacement of the engine carrying it.

```mermaid
flowchart LR
    SEA[Changing models and providers] --> BODY[Current model body]
    BODY --> HOUSE[House pressure vessel]
    HOUSE --> ROOMS[Rooms]
    HOUSE --> CHARTS[Canon and provenance]
    HOUSE --> SONAR[Vault and AKASHA retrieval]
    HOUSE --> ORGANS[Deterministic organs]
    HOUSE --> GIGA[GIGA cognitive workers]
    CHARTS --> BODY
    SONAR --> BODY
    ORGANS --> BODY
    GIGA --> BODY
```

The metaphor explains the design; it is not a claim about metaphysical identity.
The implemented contract is concrete.
Explicit room state, attributed retrieval, durable PostgreSQL records, single-transaction paper boats, and atomic chat checkpoints (`crates/host/src/chat.rs`) survive closed sessions, Host restarts, and model changes.

## One project can stay light

All House tools call the Host (`crates/host/`).
Vault executes attributed BM25F and exact retrieval over configured Markdown,
JSON, JSONL, and text roots without PostgreSQL, embeddings, or a GPU
(`crates/vault/`).
The Windows installer bundles PostgreSQL and NATS for the full AKASHA profile,
while Vault itself stays file-authoritative.

That keeps the smallest useful path direct:

```mermaid
flowchart LR
    FILES[One or more projects] --> VAULT[Vault]
    TASK[Current question] --> VAULT
    VAULT --> EVIDENCE[Bounded attributed excerpts]
    EVIDENCE --> AGENT[Existing AI work tool]
```

AKASHA is the governed PostgreSQL authority profile (`crates/akasha/`).
It adds PostgreSQL 18.4-2, `pgvector` 0.8.6, local 2048-dimension Nemotron embeddings, and field-aware BM25F.
It also adds typed memories, amendments, typed lessons, supersession, SQL operator scoping, and the GIGA substrate.

Vault and AKASHA are not “small database” and “large database.”
Vault treats configured local files as corpus authority.
AKASHA provides governed typed database authority of its own.

## Retrieval is not authority

Similarity answers “what may be relevant?” It never answers “what is true?”

```mermaid
flowchart TB
    SRC[Observed sources] --> STORE[Typed stores]
    STORE --> CANON[Canon and current authority]
    STORE --> MEMORY[Memory and lessons]
    CANON --> RETRIEVE[Bounded retrieval]
    MEMORY --> RETRIEVE
    RETRIEVE --> CONTEXT[Model context with attribution]
    EVENT[Conversation and harness events] --> GIGA[GIGA Stage 1]
    GIGA --> CAND[Candidates]
    CAND -. review and authorized promotion .-> STORE
```

AKASHA enforces this authority order in PostgreSQL and native Host code:

1. PostgreSQL is authoritative for AKASHA records, spirit records, spellbooks, and spell state.
2. Canon outranks loose memory; supersession preserves history without erasing prior rows.
3. Memories, memory amendments, and typed lessons keep explicit provenance and lifecycle state.
4. Retrieval exposes bounded evidence; ranking score never creates authority.
5. GIGA candidates remain proposals until reviewed and promoted.
6. Anamnesis offers counsel from lived repetitions; counsel never becomes canon.
7. Markdown on disk preserves provenance without becoming a shadow authority.

## Cognitive offloading

The governing engineering rule is direct:

> If the system solves the same cognitive problem twice, the second occurrence
> is evidence of a missing organ.

This rule does not compile judgment into rigid scripts.
It separates two kinds of work:

| Keep with models | Move into deterministic machinery |
|---|---|
| Ambiguity and interpretation | Known transforms and schemas |
| Exploration and hypothesis | Validation, proofs, and integrity checks |
| Taste and disagreement | Stable routing and lifecycle transitions |
| Novel exceptions | Repeated lookups and bounded retrieval |
| Relationship register | Authority constraints and provenance |
| Final meaning | Idempotence and delivery mechanics |

Tokens fund discovery instead of rebuilding known machinery on every wake.
The project has not yet published a controlled net token-savings study; see
[Evidence](./EVIDENCE.md) for current proofs and open experiments.

## The current organism

At commit `cf940f2` (Host API `3`, 53 migrations), the implemented organism includes:

- **Live rooms and continuity:** PostgreSQL `spirits` table with live `NOTIFY athanor_spirits` (`athanor summon`/`retire`/`rename`/`move`/`spirits`), Presence reload, single-transaction paper boats, and atomic chat checkpoints.
- **Retrieval and authority:** Vault file-authoritative retrieval and AKASHA hybrid BM25F plus semantic recall. This includes the semantic vocabulary bridge, memory amendments, typed lessons, design docs, and `ttsr-approved` triggers.
- **Operator canon and SQL scoping:** `units` (`ltree`) and `operators` tables enforce pre-retrieval SQL visibility across `units`/`up` for memories and `company`/`private` for canon. Presence frames carry operator cards.
- **Orihon live fold tree:** append-only room conversation books with a live binary tree of one-line summary nodes (`crates/origami/src/orihon/live/`, `crates/akasha/src/orihon_folder/`).
- **Spells and formal gatekeeper:** reusable workflows (`0053_spells.sql`, [Spells](./SPELLS.md)) with a live 3-trial `locust-swarm` baseline. Pure laws in `laws/spell_gate/` prove in Bend `2.0.41` and Lean `v4.34.0` in CI.
- **PostgreSQL spellbooks and worker lanes:** shared `house` and per-room familiar spellbooks (`0049_spellbook_pages.sql`) returning validated `spawnPacket` receipts without silent worker spawning.
- **Hallways, Docket, Anamnesis, and GIGA:** cross-room Hallways with Bell and Knock, Docket quests, and Anamnesis counsel. Opt-in Hippocampus Stage 1 adds `curio` review state (`ATHANOR_GIGA_ENABLED=1`).
- **Multi-harness adapters:** `adapters/omp` (64 tools), `adapters/house-mcp` (50 stdio MCP tools), and `adapters/antigravity` share `adapters/core`. Multi-room Pulse serves 18 Host routes.

## Why the provocative voice exists

The original README pushed back against readers who treated the project as
another `memory.md` prompt wrapper before inspecting its authority model.
That bluntness served as a filter:

- do not confuse flat Markdown files with a governed memory substrate;
- do not call vector similarity an epistemology;
- do not call prompt self-editing reliable self-improvement;
- do not pay model tokens for work that deterministic organs and verified proofs can enforce;
- do not advertise future architecture as shipped capability.

That thesis still belongs here.
For exact runtime wiring, read [Architecture](./ARCHITECTURE.md).
For the full topic-by-topic reading map, read [Explaining The Athanor](./EXPLAINING_THE_ATHANOR.md#recommended-reading-by-question).
