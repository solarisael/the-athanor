# Chat say

A say is one operator message for the live session that owns a room's chat.
Hearth owns the phases in `crates/hearth/src/machines/chat_say.rs`.
`SayTurn` in `crates/sessions/src/chat.rs` drives one delivery attempt.

**`settled` means the operator message is durable in the recipient inbox. It does not mean that the spirit replied.**

## Moves

| From | Event | To |
|---|---|---|
| `queued` | `dispatch` | `dispatched` |
| `queued` | `refuse` | `refused` |
| `dispatched` | `begin_stream` | `streaming` |
| `dispatched` | `settle` | `settled` |
| `dispatched` | `timeout` | `timed_out` |
| `dispatched` | `refuse` | `refused` |
| `streaming` | `settle` | `settled` |
| `streaming` | `timeout` | `timed_out` |
| `streaming` | `refuse` | `refused` |

`settled`, `timed_out` and `refused` are terminal.

## Rules

- The Host moves a say from `queued` through `dispatched` to one terminal phase. It does not stream inbox deliveries.
- `SayTurn::stream_until` is the library path for a streaming recipient. No Host command calls it.
- Only a live session that attached as the chat recipient can receive a say. Without one, the say is refused. The Host never broadcasts or reroutes it.
- The deadline is 30 seconds. It limits admission to the inbox transaction, not a write that has already started. Thus a slow write cannot report a false timeout.
- An unconfirmed write ends in `refused`, with failure class `outcome_unknown`. The message can still be in the inbox.
- A turn ID that is still in the room's history of 4,096 turns is refused as a duplicate.
- Only a settled say publishes a `chat_delta`. Refused text never replaces an accepted message.
- The Host records the moves of failed attempts too.

`ChatMirror` in `adapters/core/src/mirrors.ts` follows Host phases. It ignores a move backward or out of a terminal phase, and it never advances a say itself.
For the inbox and its lease, see [Session lease](minor.md#session-lease).

Tests: `crates/sessions/tests/coordination.rs`, `crates/portable/tests/registry.rs`, `adapters/core/tests/mirrors.test.ts`.
