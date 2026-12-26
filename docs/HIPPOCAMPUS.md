# GIGA and Hippocampus

GIGA is a review queue for things a room might want to keep. Hippocampus is its extraction worker: it reads captured conversation turns and proposes candidates.

A candidate is a pointer to evidence, not a memory. Recall and lesson searches cannot see it until someone in the room promotes it.

GIGA needs a PostgreSQL House. In Vault, its tools return `postgres_required`.

## What works today

| Part | State |
|---|---|
| Queue, leases, retries and purge | Built in `crates/giga/src/queue.rs` |
| Candidate review and promotion | Built, with seven `giga_*` tools for OMP and MCP |
| Room worker | Built. Each open PostgreSQL room runs one |
| Turn capture | **Not connected.** `Store::capture` exists, but no adapter or Host command calls it |

Until capture is connected, ordinary conversation adds nothing to the queue. An empty candidate list is the normal result in a new House. `athanor-import` can add earlier events and candidates when it can verify their source text.

Orihon is a separate archive. Turning on `/orihon log` does not feed GIGA.

## How an event becomes a candidate

1. A capture stores 1 to 8 turns, each at most 16,384 bytes, with their roles and SHA-256 digests. An exact retry returns the same event. Changed text under the same key is refused.
2. The room worker checks the queue every second and leases one event for 300 seconds.
3. The extractor reads the user turns and proposes at most one line from each.
4. The candidates and the finished event commit together. Each candidate cites the exact source IDs that support it.

The extractor in `crates/house-runtime/src/background/extraction.rs` runs inside the Host. It uses no model and sends no text elsewhere. From each user turn it takes the first line that:

- has at least three words and at most 2,048 characters;
- does not end with a question mark;
- does not already appear in the opening text of the eight newest memories that the room can recall.

This is a simple text rule. It does not judge importance, detect paraphrases or choose between a memory and a lesson. The reviewer does that.

With the optional [Jev judge](../INSTALL.md#host-settings) on, a room outside `quiet` mode sends its captured user turns and up to eight memory excerpts to Jev first. If Jev fails for any reason, the text rule above decides instead.

A temporary failure or a timeout returns the event to the queue. The fifth failed attempt moves it to `dead_letter`. Invalid evidence goes there at once. A worker failure does not block conversation, Recall or memory writes.

## Review candidates

Start with `giga_health`:

| Field | Meaning |
|---|---|
| `backlog` | Events waiting or leased |
| `dead_letter` | Events that failed for good and have not been purged |
| `failure_streak` | Dead letters since the last completed event |
| `oldest_age_secs` | Age of the oldest waiting or leased event, or `null` |

Then list what needs a decision:

```json
{ "state": "pending", "limit": 20 }
```

`giga_candidate_list` returns the newest candidates first, 100 by default. For the next page, pass the last `candidate_id` as `before`. Each candidate has a `summary` and its `proof_ids`. The tools do not return the source text, so check a claim you cannot confirm from memory before you promote it.

| Decision | Tool | Result |
|---|---|---|
| Keep for later | `giga_review` with `park_curio` | `curio` |
| Bring a Curio back | `giga_review` with `revisit` | `pending` |
| Reject | `giga_review` with `dismiss` | `dismissed`, final |
| Keep as a durable record | A promotion tool | `promoted`, final |

```json
{ "candidate_id": 42, "event": "park_curio", "note": "Wait for the second test run." }
```

`giga_review` refuses `promote`, because a promotion must also write its record. Nothing returns a Curio to review automatically.

## Promote a candidate

Write the title and body yourself. The summary is only a starting point.

| Tool | Writes | `target` fields |
|---|---|---|
| `giga_promote_memory` | A private memory in this room | `title`, `body` |
| `giga_promote_coding_lesson` | A coding lesson in this room | `slug`, `title`, `body`, optional `tags` |
| `giga_promote_project_lesson` | A project lesson in this room | `project`, `slug`, `title`, `body` |

```json
{
  "candidate_id": 42,
  "note": "Confirmed by the release run.",
  "target": {
    "slug": "extract-before-verify",
    "title": "Verify the extracted archive",
    "body": "Extract the archive into a clean directory and run the documented command there."
  }
}
```

The decision, its audit row and the new record commit together or not at all. The Host takes the room and operator from the connection, never from the arguments.

> **Warning:** Promotion with a lesson slug that this room already uses in the same family replaces that lesson's title and body. Search for the slug first.

Promoted memories get no embedding. Lexical Recall can find them; semantic Recall cannot.

## Clean the queue

`giga_queue_maintenance` with `operation: "check"` lists finished events that produced no candidates. Use `operation: "purge"` to delete them. Both handle 100 events unless you set `limit`.

A purge never removes waiting or leased events, or events with candidates. It deletes the captured text but keeps the turn identity, so the same turn cannot enter the queue again.

## Rules for changes

- Never write a memory, lesson or canon entry without a review.
- Never cite Recall context as proof. Only captured sources count.
- Keep every read and write inside one room.
- Move states only through `crates/hearth/src/machines/giga.rs`. The database refuses other moves.
- Keep the audit append-only.

A familiar can also propose a candidate with `familiar_propose`, at most three for each task book. It enters the same review queue, tagged with the familiar, book and project. See the [roadmap](./ROADMAP.md) for planned work.

## Related guides

- [Retrieval](./RETRIEVAL.md): how promoted memories are found
- [Lessons](./LESSONS.md): how promoted lessons are used
- [Security](./SECURITY.md): data boundaries
