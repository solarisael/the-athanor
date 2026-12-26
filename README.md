# The Athanor

The Athanor gives AI sessions a local place to leave evidence. A new model can pick up a handoff, find a decision, see its corrections and check the source without replaying the entire conversation.

**[Athanor ↔ Plain Technical Term](docs/VOCABULARY.md)** · [How it works](docs/EXPLAINING_THE_ATHANOR.md) · [Install](INSTALL.md) · [Use it](USAGE.md)

## Choose a room backend

- **Vault** searches local files. Start here for a project folder without a database.
- **PostgreSQL** adds shared memory, canon, lessons, session handoffs, collaboration and review queues. Supply PostgreSQL and NATS with JetStream. Semantic retrieval is optional.

One Rust Host serves rooms on `127.0.0.1:4174` by default. Pulse, the browser interface, uses a separate loopback proxy on `127.0.0.1:4175`. Neither is a public endpoint. Read [Security](docs/SECURITY.md) before sharing a machine.

## Connect a harness

OMP registers 67 tools. The stdio House MCP server exposes 59 of them. Antigravity hooks prepare context and record Orihon turns; they are not a third full tool catalog. All three use [the same definitions](adapters/core/src/catalog.ts). Tool availability also depends on the backend.

In PostgreSQL mode, start with `wake`, use `recall` for a specific question, and finish with `sleep`. Use `amend_memory` to attach a correction without rewriting history. For automatic context, choose a Recall policy separately from conversation recording. Orihon starts off; its optional folding uses no model.

## Find the right contract

| Question | Read |
|---|---|
| Why build this? | [The House](HOUSE.md) · [For explorers](docs/FOR_EXPLORERS.md) |
| How do I describe a room? | [Identity guide](IDENTITY_GUIDE.md) |
| What enters a prompt? | [Retrieval](docs/RETRIEVAL.md) · [Lessons](docs/LESSONS.md) |
| What is proposed, reviewed or promoted? | [Hippocampus](docs/HIPPOCAMPUS.md) |
| How do I record repeatable work? | [Spells](docs/SPELLS.md) |
| Where does a change belong? | [Architecture](docs/ARCHITECTURE.md) · [State machines](docs/state-machines/README.md) · [Agent rules](AGENTS.md) |
| What is proven, missing or planned? | [Evidence](docs/EVIDENCE.md) · [Limitations](docs/LIMITATIONS.md) · [Bugs](BUGS.md) · [Roadmap](docs/ROADMAP.md) |

[Release history](CHANGELOG.md) and [archived designs](docs/history/) describe their own revisions, not the current contract.

Apache License 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
