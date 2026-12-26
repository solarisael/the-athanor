# House Lessons

A lesson is a reusable rule. A memory records something that happened. PostgreSQL holds the lessons; a Vault House has none.

## Choose a family

| Family | Use it for | Extra field |
|---|---|---|
| `coding` | Engineering and process rules that hold in any repository | Optional `tags` |
| `project` | Rules that are true because of one project | Required `project` |
| `writing` | Prose, voice and register | None |
| `design` | Design-system taste and the reasons for it | None |
| `audio` | Speech and audio pipeline rules | Required `stage` |

Ask these questions in order:

1. Did this happen once? Save a memory.
2. Is it true only because of this project? Save a project lesson.
3. Would it still be right in another repository with the same tools? Save a coding lesson.

Design tokens, components and contracts belong in `design_doc_write`. A design lesson explains when and why to apply them.

## Write a lesson

Use `remember` with `kind: "lesson"`:

```json
{
  "kind": "lesson",
  "family": "coding",
  "slug": "verify-extracted-archive",
  "title": "Verify the extracted archive",
  "body": "When packaging changes, build the archive, extract it into a clean directory and run the documented command there. Reading the build script does not prove the layout.",
  "tags": ["release", "archive"]
}
```

Put the trigger, the action, the reason and the proof in the body. There are no separate fields for them. A title can have 200 characters and a body 16,384.

- New lessons belong to the current room. `remember` cannot write a lesson to the commons.
- The slug identifies a lesson within its family and room. Writing the same slug again replaces the title and body and keeps the trigger. A project lesson cannot take a slug that another project uses.
- To import a skill or guide, split it into single rules, drop outdated ones and search for duplicates first. Keep the source file when its exact wording matters.

## Find lessons

`lessons` searches one family across the current room and the House commons:

```json
{ "family": "project", "project": "the-athanor", "query": "release archive" }
```

| Argument | Effect |
|---|---|
| `query` | English full-text search over title and body, best match first |
| `ids` | Exact lessons. A project query can then omit `project` |
| `project`, `tag`, `stage` | Exact filters |
| `trigger_only` | Only lessons with an armed trigger |
| `limit`, `offset` | Page size and position |

`limit` defaults to 12, or to all requested lessons when you pass `ids`. You can set any limit from 1 to 65,535. When `more` is true, raise `offset` by the number of lessons returned.

The reply has this shape. It does not repeat the family you asked for:

```json
{ "type": "commons", "action": "lessons_query", "lessons": [], "more": false }
```

Each lesson has its `id`, `scope`, `slug`, `title`, `body` and `tags`, plus `project`, `stage` and `trigger` when set. A missing ID is not an error, so compare the returned IDs with your request.

## Change or delete a lesson

`update_lesson` needs the family, ID and exact current title. The title check stops an edit based on an old copy.

```json
{
  "target": { "family": "coding", "id": 123, "expected_title": "Current title" },
  "patch": { "body": "The corrected rule." }
}
```

A patch can change `title`, `body`, `tags` and `trigger`. Omitted fields stay the same. `tags` and `trigger` are replaced whole.

| Lesson | Read | Update | Delete |
|---|---|---|---|
| This room's | Yes | Yes | Yes, if it never fired |
| Commons (`scope: "house"`) | Yes | Yes | No |
| Another room's | No | No | No |

An edit to a commons lesson affects every room. `delete_lesson` takes `family`, `id` and `expected_title` and cannot be undone. A lesson that has fired keeps its history, so disarm it instead.

## Automatic delivery in OMP

OMP checks new text against armed lessons in the room and the commons. It checks `write`, `edit`, `ast_edit`, `bash` and `eval` calls before they run, and the main agent's final answers after they are written.

- `block` stops the tool call and shows the lesson. In a final answer it can only show a warning.
- `remind` shows the lesson and lets the call continue.

Arm a lesson with `update_lesson`:

```json
{
  "target": { "family": "coding", "id": 123, "expected_title": "Current title" },
  "patch": {
    "trigger": {
      "condition": ["\\bTODO\\b"],
      "trigger_scope": [{ "named_tool_path": { "tool": "edit", "glob": "**/*.{ts,tsx}" } }],
      "urgency": "remind",
      "repeat_cooldown_secs": 3600
    }
  }
}
```

| Field | Meaning |
|---|---|
| `condition` | Rust regular expressions. Any match fires |
| `ast_condition` | ast-grep patterns for Rust, TypeScript, TSX, JavaScript or Python |
| `trigger_scope` | `"text"`, `"tool"`, `{"named_tool": "bash"}` or the path form above. Empty means everywhere |
| `language_keys` | Limits tool checks to languages such as `rust` or `typescript` |
| `urgency` | `block` or `remind`. **The default is `block`** |
| `repeat_cooldown_secs` | Time before a reminder can repeat in a session. Without it, a reminder appears once per session |

A cooldown never lets a repeated `block` through. To disarm a lesson, send `"trigger": {}`.

Project lessons fire only for their own project. OMP takes the project from the file or directory the call names, in this order:

1. the `ATHANOR_PROJECT` variable;
2. a slug in a `.athanor-project` file;
3. the repository name.

The check is a guide, not access control. If the Host does not answer in five seconds, OMP shows a warning and the call continues. Quiet Recall mode turns off all lesson checks, including blocks. MCP and Antigravity do not run them, so query `lessons` there.

## Familiar role lessons

An OMP subagent receives lessons instead of the room's memories and past conversation. OMP sends the subagent's name and project to `prepare_context`, which selects:

- coding lessons tagged `familiar-role:shared`, for every subagent;
- coding lessons with the tag for its role;
- project lessons, when OMP finds a project.

| Role tag | Subagent names |
|---|---|
| `familiar-role:scout` | `scout`, `smol-scout`, `cisma-kitten`, `faro-dragonling`, `caliper-fledgling` |
| `familiar-role:executor` | `executor`, `smol-executor`, `sutura-kitten`, `talha-dragonling`, `kerf-fledgling` |
| `familiar-role:tester` | `tester`, `tempera-kitten`, `crisol-dragonling`, `burr-fledgling` |
| `familiar-role:verifier` | `verifier`, `prumo-kitten`, `fiel-dragonling`, `plumb-fledgling` |
| `familiar-role:builder` | `builder`, `forja-kitten`, `lavra-dragonling` |

Any other name gets the shared and project lessons. The Host takes lessons from each group in turn and includes only whole lessons that fit. OMP allows 8,192 bytes, so keep role lessons short. Quiet mode, Vault and an empty selection add nothing, and the subagent still starts.

For work that spans several passes, a room and its subagents can share a notebook through `worker_notebook_append` and `worker_notebook_read`. It is optional and needs PostgreSQL.

## Repository lesson files

This repository keeps one query file for each stage of work:

| File | Read it |
|---|---|
| [start.jsonl](../lessons/start.jsonl) | At the start of a session |
| [plan.jsonl](../lessons/plan.jsonl) | Before the first edit or fanout |
| [build.jsonl](../lessons/build.jsonl) | Before you write code |
| [prove.jsonl](../lessons/prove.jsonl) | Before you write a test or report work as done |
| [ship.jsonl](../lessons/ship.jsonl) | Before a commit, push, pull request, issue or deploy |

Each line holds the complete arguments for one `lessons` call, with a `family` and its `ids`.

1. Submit each line unchanged, once per task.
2. Check that every requested ID came back.
3. Read every body before you start the stage.
4. Give workers the full bodies for their stages, not only the IDs.

Stop if a call fails or an ID is missing. A lesson applies when its trigger matches the task; reading it does not widen the assignment.

When you edit a file, list each family and ID pair once. A lesson can appear in more than one file. Split a line if its reply is too large to read whole.

### Reading and checking shell pages

OMP can shorten long shell output. If a reply is cut, open the saved output that the notice names. If that copy is not complete JSON either, run the same line through OMP's JavaScript eval, where `line` holds the text of that line:

```js
const { text } = await tool.lessons(JSON.parse(line));
await write("local://lessons.json", text);
```

Read the saved file in ranges. Do not lower the limit or drop IDs to make a reply fit.

To check all the files, run this from the repository root in OMP's Bash tool:

```bash
. scripts/check-lesson-pages.sh
```

`scripts/check-lesson-pages.sh` fails on an incomplete reply, a missing ID, an empty body or a repeated pair in one file. It prints a SHA-256 digest for each line that passes. It does not replace reading the lessons.
