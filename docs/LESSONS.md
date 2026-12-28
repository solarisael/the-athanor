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
| `ids` | A project query can omit `project`. Old IDs follow up to eight replacements. `redirected_from` lists the requested IDs that reached this card. |
| `include_inactive` | Set to `true` to inspect the original records instead, including archived ones. |
| `project`, `tag`, `stage` | A stage matches the stage field or a `stage-…` tag. |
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

OMP sends tool surfaces to the Host before calls run. A read can supply a path without file contents. OMP also checks the main agent's final answers after they are written.

- `block` stops the tool call and shows the lesson. It cannot retract a final answer.
- `remind` lets the call continue. OMP gives the lesson to the model, including subagents, and shows a notice. A lesson that fires on final prose can only inform a later turn.

Arm a lesson with `update_lesson`:

```json
{
  "target": { "family": "coding", "id": 123, "expected_title": "Current title" },
  "patch": {
    "trigger": {
      "condition": ["\\bTODO\\b"],
      "trigger_scope": [{ "named_tool_path": { "tool": "edit", "glob": "**/*.{ts,tsx}" } }],
      "urgency": "remind",
      "repeat_cooldown_turns": 3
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
| `repeat_cooldown_turns` | Positive number of turns before a pattern can repeat. Default: 3. Legacy `repeat_cooldown_secs` is accepted but ignored. |

OMP counts turns separately for the main agent and each worker. A pattern that fires on turn 1 can fire again on turn 4. First-contact primers still fire once per agent session. Callers of `lessons_evaluate` can pass `turn`. Without it, the Host advances the room and session counter once per evaluation.

A cooldown never lets a repeated `block` through. To disarm a lesson, send `"trigger": {}`.

A file language or named tool path can give a `remind` notice without a content pattern. A `block` still needs a regular expression or AST pattern. The Host also selects cards by language tags and work stage. The first matching contact gives the reminder to that agent in the tool result. For example, `cargo test` starts `prove` and `git push` starts `ship`.

The check is a guide, not access control. If the Host does not answer in five seconds, OMP shows a warning and the call continues. Quiet Recall mode turns off lesson checks, including blocks.

## Select a project

In OMP, `/magus` sets Work mode and shows the current project. `/magus <project>` also pins a project. Complete the argument to see live choices. Use `/magus clear` or `/magus none` to clear it. `/project` selects a project without changing Recall mode.

Other clients can call `active_project` and `set_active_project` with a `session_id`. Send `project: null` to clear. Omit the session for a room default. Use the same session on `prepare_context` and `lessons_evaluate`. A worker can send `project_session_id` on tool calls to share a project while keeping its own reminder history.

OMP checks `.athanor-project` first, then the local Git origin, falling back to the checkout name when there is no origin. A known local repository takes priority. Remote paths and shell text never select a project. Without a selection, the first edit outside Quiet mode reminds the primary agent once per session of the available projects.

Otherwise a pin wins over a project named in a prompt. For ambiguous work the Host can ask Jev to choose from visible projects, `same` or `none`. If Jev is off or does not answer in time, the Host keeps the local selection. Conversation alone does not load project cards.

The first work turn for a project shows up to 16 live titles and the start map, within the request budget. Use `lessons` for full bodies. To make a map, tag a project card `type-project-map` and `stage-start`.

## Skills in OMP

To offer a skill on first contact, add selectors to `SKILL.md` frontmatter. Each selector is a list. A match on any list gives the agent a hint to read the skill, not the skill body.

```yaml
extensions: [astro, css]
stages: [prove]
commands: [bun test]
specialties: [design]
projects: [example-site]
```

## Familiar lessons

Give each subagent a specific task. With `familiar` set, `prepare_context` returns at most eight cards. The name does not decide which lessons apply. The Host keeps relevant landmines first, then balances shared, project, task and specialist cards. It uses words when embeddings are unavailable.

Pass `stage` (`start`, `plan`, `build`, `prove` or `ship`) and `specialty` to add guidance. For example, give a two-line coding lesson the tag `familiar-role:verifier` or `specialty-design`. A worker with specialty `verifier` or `design` receives that stance inside the same limit. Change the lesson to change the stance.

OMP allows 8,192 bytes. Short cards can stand in for long lessons. The familiar can also receive its own wake notes, never personal Recall or past conversation. Quiet mode and Vault do not supply familiar lessons.

For work that spans several passes, a room and its subagents can share a notebook through `worker_notebook_append` and `worker_notebook_read`. It is optional and needs PostgreSQL.

## Structural checks after edits

The retry limit and environment overrides apply to mid-edit feedback only. The [commit gate](../USAGE.md#check-a-git-tree) compares changed files with their Git baseline using the default limits.

OMP checks the complete result of a write, edit or applied AST rewrite for the room and its subagents. The check runs on Vault and PostgreSQL. It is separate from Recall and lesson triggers. It supports Rust, TypeScript, TSX, JavaScript and Python. It skips generated files, dependencies and test fixtures.

- Review functions above 10 decision points. Correct functions above 15 and modules above 60.
- Keep functions within 60 lines and files within 350. To change these limits, set `ATHANOR_FUNCTION_LINES` and `ATHANOR_FILE_LINES` to positive integers up to 65,535 before starting OMP.
- Separate a long sequence of reads, guards and actions with blank lines (lesson 200).
- Review groups of flags that change in separate branches. Make the allowed states and transitions explicit (lessons 687 and 114).

A failed check does not undo the edit. Read the reported location and measurement. Check the full project lessons, identify your current step and fix the file before you continue. After two failed checks on the same file, OMP stops forcing retries for that agent until the file passes.

When OMP has the original snapshot, it reports new or worse violations. The `structural_check` tool also accepts a full `source`, its `path` and an optional `before` snapshot. The Host never opens the path. If OMP cannot get the complete file, fit it in the 2 MiB request or reach the Host, it warns instead of checking a fragment.

