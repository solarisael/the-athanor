# Retrieval

The House finds older evidence in two ways: you call `recall`, or an adapter calls `prepare_context` before the model answers. A result is evidence to check, not an instruction.

## Search with Recall

```json
{ "query": "release archive layout", "limit": 20 }
```

Use one to three distinctive names, terms or phrases. `query` allows 512 characters. `limit` defaults to 12 and accepts 1 to 65,535.

Each hit has an `id`, `title`, `excerpt` and `score`. An excerpt has at most 640 characters in PostgreSQL and 900 in Vault. Recall does not return the full body. A score orders the hits of one search; it does not measure truth, and scores from different searches do not compare.

Recall searches the current room and, in PostgreSQL, the House commons. It cannot search another room. To ask one, use `hallway_knock_create`.

### PostgreSQL

A memory qualifies when at least one of these matches:

| Match | Rule |
|---|---|
| Words | A query word in the title, body or kind. Title words count most |
| Spelling | Trigram similarity of at least 0.30 |
| Date | A `YYYY-MM-DD` in the query equals the memory's event date |
| Meaning | Cosine similarity of at least 0.35, when embeddings are on |

Common English and Portuguese filler words are ignored. Spelling is checked against titles and against the bodies of the 64 best word matches, so a typo that occurs only in another body can miss.

Recall leaves out superseded and archived memories, paper boats and records the operator cannot see. Paper boats come from `wake`. Memory IDs are not search terms.

Matching canon entries follow the memories, with IDs such as `canon:12` and a score of 0. They share the limit, so a full page of memories hides them. Use `canon_read` when you need canon.

### Vault

Vault searches the room's folder and reads the files again for each query. It needs no database or index.

- It reads `.md`, `.markdown`, `.json`, `.jsonl` and `.txt` files up to 512 KiB, and at most 5,000 files.
- A hit's `id` is the file path within the room folder.
- Path, title, heading, tag and key matches count more than body matches. Exact phrases get a boost.
- An identifier such as `lesson_update` must occur in the passage.
- It follows the ignore rules at the top of the room folder. It skips symbolic links, build and dependency folders, and names that suggest secrets.

Skipped files and reached limits appear in the Host log as a warning count. The search reply does not show them.

## Turn on semantic search

PostgreSQL Recall uses words only until you configure an Ollama-compatible embedding endpoint. Set both the URL and the model, or neither:

| Host variable | Value |
|---|---|
| `ATHANOR_EMBED_URL` | HTTPS, or HTTP on `127.0.0.1`, `[::1]` or `localhost`. No credentials, query string or fragment |
| `ATHANOR_EMBED_MODEL` | The exact model name |
| `ATHANOR_EMBED_DIMENSIONS` | Vector length, 1 to 16,384. Default 2,048 |
| `ATHANOR_EMBED_TIMEOUT_SECS` | 1 to 120. Default 10 |

> **Warning:** The endpoint receives Recall queries, memory bodies (including private ones) and lesson text.

A successful write confirms that PostgreSQL saved the record, not that the vector is ready. The Host waits up to two seconds for the vector, less near the request deadline. A slow request continues in the background. Until it finishes, search by words. If all eight write slots are busy, the Host skips the new vector and logs the record ID.

If the endpoint fails, Recall falls back to words and `remember` still saves the memory. Only the Host log reports it. Recall compares only vectors from the configured model with the configured length. A model change does not embed older memories again. When you import a House, pass the model that made its vectors with `athanor-import --embedding-model`.

## Automatic context

| Client | When | Budget |
|---|---|---|
| OMP, main agent | Before each prompt | 8,192 bytes |
| OMP, subagent | Before each prompt; [lessons and its own wake notes](./LESSONS.md#familiar-lessons) | 8,192 bytes |
| Antigravity | At session start and on the first model call for a prompt | 4,096 bytes |
| MCP | When the client calls `prepare_context` | `max_bytes` |

The main agent's context holds up to five Recall hits and up to four excerpts from the Orihon archive. OMP searches with the first 512 characters of the prompt. Short replies such as "ok" or "thanks" do not search. Call `recall` yourself when an answer depends on older facts.
+
+OMP sends each unchanged canon or memory entry once while it remains in the model's context. A different excerpt or a correction can appear again. After compaction or a session reset, OMP can send the entry again. This filter does not change manual tool results. Antigravity does not report which entries remain in context, so it can repeat entries.

Pass `session_id` on each `prepare_context` call for [project continuity](LESSONS.md#select-a-project). `project` identifies the repository. `stage` selects a work step. With `familiar`, the Host returns lessons and the worker's own notes, never personal memories or past turns. `specialty` adds role guidance without changing the worker's identity.

`opening` names the harness and session that is starting. With room in the budget, the reply ends with `## Picked up from other sessions`. The House looks back up to 256 pages for at most six attributed turns from the last 24 hours, newer than the latest paper boat. It stops at this session's first eligible turn on the way back. A late arrival can appear even if it was said earlier. A large import can put a live turn beyond the scan. The excerpts use at most half of `max_bytes`, with the largest share for the newest turn.

Antigravity sends `opening` when a conversation starts. OMP sends it with the first prompt after a session opens, resumes or switches, unless it already has a folded history to show. Later prompts do not request another pickup. Turning recording `off` stops pickup but not ordinary context requests: the start of the prompt still goes to your House.

### Recall mode

Read the room's mode with `recall_policy` and change it with `set_recall_policy`. The modes are `auto`, `conversation`, `work`, `mixed` and `quiet`.

In `auto`, a work request can start with a greeting. A file path or a task in the opening clause can also signal work. Work and mixed turns can include lesson cards. A project name alone does not turn conversation into work. The `quiet` mode stops automatic Recall, archive excerpts, turns from other sessions, familiar lessons and lesson triggers. Manual `recall` works the same in every mode.

## Save and correct memories

Use `remember` for an event, decision or preference:

```json
{
  "kind": "memory",
  "title": "Archive layout decision",
  "body": "We put the adapter at the archive root so that the documented command works after extraction.",
  "scope": { "scope": "private" },
  "event_date": "2026-12-26"
}
```

`scope` controls who can read it:

| Scope | Readers |
|---|---|
| `private` | The operator who wrote it |
| `company` | Every operator |
| `up`, with `min_elevation` | The writer, and operators with a higher rank in the same or a parent unit who meet the minimum |

`room` controls where it lives. Omit it for the current room, or use `"house"` for the commons. To share a memory with every room and operator, set both `"room": "house"` and `"scope": {"scope": "company"}`.

Vault accepts only private memories in the current room, without `event_date` or `supersedes`.

When a fact changes:

- **Replace it.** Pass the old ID as `supersedes` in a new memory. Recall then returns only the new one. For a commons memory, also set `"room": "house"`.
- **Add a correction.** `amend_memory` takes `target_id` and `changed` and keeps the original active. You can correct your own active memories in this room or in the commons, regardless of scope. You cannot correct paper boats.

On an amended memory, `recall` returns `amendments` as an array of correction strings in append order. An unamended hit omits the field. Pulse shows the original excerpt followed by its corrections. `prepare_context` puts the newest correction first, flattens line breaks and clips the row to its share of the byte budget. Read the hit directly for the complete corrections.

## Follow a thread

A thread links memories in order. It needs PostgreSQL and works within the current room.

```json
{ "thread": "Website / Work page", "memory_ids": [2935, 2936] }
```

`thread_memories` adds existing memories. Each new member follows the latest earlier member by date, then ID. Existing links do not move, so a memory dated between two linked members starts a branch.

`unthread_memories` also needs a `reason`. It archives the membership and joins the remaining chain. Neither tool changes a memory, and one unavailable ID refuses the whole call.

Set `include_neighbors: true` in `recall` to add up to six linked memories to each hit. A neighbor can be superseded, so check its `authority_state` and `superseded_by`. Neighbors do not change the order of the hits.

## Read canon

Canon holds settled facts by name. Prefer it when a memory disagrees.

```json
{ "selector": { "by": "name", "name": "Athanor" }, "include_history": true }
```

You can also select by `id` or by `subject`, with an optional name. `canon_read` covers the current room and the House, within the operator's visibility. `canon_write` can write only the current room's canon. Pass `supersedes` to replace an entry and keep its history.

## Search past conversation

Orihon archives OMP and Antigravity conversation when the room turns it on. It works in PostgreSQL and Vault.

| Command | Effect |
|---|---|
| `/orihon status` | Show the mode |
| `/orihon off` | Stop recording and keep the archive. New rooms start here |
| `/orihon log` | Save completed exchanges |
| `/orihon fold` | Save them and replace older turns in the prompt with short extracts. No model is used |

Subagent conversation is not archived. Known credential patterns are masked before storage, but a secret in another form can remain.

The `orihon` tool reads the archive in every mode:

| `mode` | Arguments | Returns |
|---|---|---|
| `search` | `query`, optional `limit` (default 10) | Excerpts from the newest 256 turns |
| `range` | `start`, optional `limit` (default 64) | Original turns, after masking |
| `view` | Optional `start` and `end` | The widest folds, with originals where no fold exists |
| `unfold` | `level` and `first` | The two folds or the original turn inside one fold |
| `recent` | Optional `limit` (default 10), `harness` and `harness_session_id` | The newest turns of the room, one harness or one session, from the newest 256 |

A turn's `origin` names the harness and session and, when known, the source turn, model and time it was said. Short tags show only the last eight ASCII letters or digits of a session ID; they can coincide or be absent. Use the full ID for filtering. Older turns, clients that send no origin and legacy records with unusable metadata can leave a turn unattributed. `recorded_at` is when the House stored the turn, when the date fits years 1 through 9999.

`wake` also returns `recent`: excerpts of the turns that a starting session would pick up.

A `range`, `view` or `recent` page also ends near 512 KiB. When `next` is set, continue with it as `start`. An archived turn shows what was said, not what is true.

## Consult the Cabinet

The Anamnesis Cabinet keeps counsel from repeated experience. A pillar is a standing principle. A cycle is a pattern to check against the present; it does not prove that the pattern is happening again.

- `anamnesis` with `mode: "wake"` returns the drawers meant for session start.
- `anamnesis` with `mode: "consult"` and a `query` searches this room's drawers and the commons.
- `anamnesis_write` adds a drawer, or appends a repetition to a cycle in this room by its exact title.

Reads return up to 10 drawers by default, each with its three newest repetitions. A wake reply fits in 8 KiB including the response envelope. It stops before the first drawer that would not fit, even if that is the first drawer. Use `consult` with a distinctive title to read a large drawer in full.

`omitted_drawers` counts eligible matches left out by the row or byte limit. Wake cycles without a verification note are counted separately: `unverifiable` lists their IDs and `omitted_unverifiable` counts IDs that did not fit. The Cabinet needs PostgreSQL.

## When a search misses

1. Search again with fewer, more distinctive words. Try the event date.
2. Raise `limit`. Canon may be hidden behind memories.
3. Check the room. Another room's memories never appear.
4. Check the scope and operator. The reply does not say that a hidden record exists.
5. Look for a replacement. Recall leaves out superseded memories; `include_neighbors` can show them in a thread.
6. For a paraphrase, check the Host log for an embedding failure.
7. In Vault, check the file type, size and ignore rules.
8. Search `orihon` if the fact was said but never saved.

No result means that this search found nothing. It does not prove that the event never happened. Measured results are in [Evidence](./EVIDENCE.md).
