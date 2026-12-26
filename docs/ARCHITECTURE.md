# Clean-core architecture

[Terminology](VOCABULARY.md) · [Install and layout](../INSTALL.md) · [Trust boundaries](SECURITY.md) · [Transition contracts](state-machines/README.md)

## Processes

| Binary | Responsibility | Source |
|---|---|---|
| `athanor` | Install, update, recover, inspect and launch local components | `crates/athanor-install` |
| `athanor-host` | Serve the active rooms of a House; default `127.0.0.1:4174` | `crates/host`, `crates/house-runtime` |
| `pulse-proxy` | Serve Pulse and proxy permitted operations; default `127.0.0.1:4175` | `crates/pulse-proxy`, `pulse/src` |
| `athanor-import` | Import an earlier PostgreSQL House into a separate target | `crates/house-import` |
| `omp-keeper` | Supervise an OMP process through an authorized restart | `crates/omp-keeper`, `crates/interactive-process` |

The Host owns the backend. A harness sends a command, not a database query. The browser reaches the Host through Pulse; the proxy supplies the bearer token. Pulse displays chat, receipts and Recall results, and can send Hallway messages and knocks. It is not a general-purpose tool client.

## Follow a request

1. `adapters/core/src/catalog.ts` composes the tool definitions with `adapters/core/src/organs.ts`. Each definition has a strict input schema, command tags and surface flags. `adapters/omp` registers 67 tools; `adapters/house-mcp` exposes 59 over stdio. `adapters/antigravity` uses the two context operations. [Recount them](EVIDENCE.md#tool-inventory) rather than counting wire variants.
2. `crates/host/src/lib.rs` serves public `GET /health`. Under `/room/{room}`, `POST /session` and `GET /ws`, `/spirits` and `/insula/status` require authentication. The route selects an active room. The Host caps incoming bodies and WebSocket messages at 2 MiB.
3. `crates/protocol` defines envelopes, commands, replies and events. The TypeScript response validators live in `adapters/core/src/wire.ts` and `adapters/core/src/organ-wire.ts`. A protocol-only operation such as a subscription is not another tool.
4. `crates/dispatch` selects the backend. `crates/dispatch-context` checks the bound identity, protocol version, hop budget and expiry. A client cannot switch rooms by editing envelope metadata.
5. The owning store applies domain rules. `crates/hearth` contains pure transitions; `substrate/schema_v1.sql` and organ-specific SQL enforce persistence constraints. A telemetry failure after commit does not undo the write. Check the resulting state before retrying.

## Backends

**Vault** searches the room's files with `crates/vault-index`. Local control records and journals are separate from search results. There is no automatic database fallback for an unsupported operation.

**PostgreSQL** uses AKASHA for memory and canon, with separate owners for lessons, conversations, worker notes, queues and collaboration. Supply NATS with JetStream for the PostgreSQL House. [Installation](../INSTALL.md#prepare-postgresql) covers provisioning. Room isolation and operator visibility apply before results enter a prompt.

## Context is a projection

`recall` returns ranked evidence. For a memory, `crates/dispatch/src/postgres.rs` forwards ordered corrections and optionally thread neighbors. Canon and Vault hits carry no corrections. A supplied manual read `limit` uses a nonzero 16-bit integer where the schema offers it; that does not enlarge automatic prompt budgets.

`prepare_context` renders through `crates/presence/src/frame.rs`. A normal turn can include Recall and past turns. Corrections appear newest first, on the same line as the memory, before its original excerpt. A familiar request instead selects complete shared, role and project lessons. [Worker notes](../USAGE.md#work-with-task-notebooks) require an explicit read; they are not a hidden prompt or a separate identity.

`recall_policy` and `set_recall_policy` govern automatic context. `orihon_mode` independently governs capture. In `fold` mode, `ExtractiveCondenser` in `crates/orihon-fold/src/condense.rs` selects text deterministically. No summarization model or provider credential is needed. [Originals remain available](state-machines/orihon-mode.md#live-view).
