# House Lessons

Status: current. Verified against the code at commit `cf940f2`.

Lessons preserve reusable guidance in typed stores. They are not a second name for memories.

## Repository query files

The `lessons/` folder contains complete arguments for the `lessons` organ, one file for each stage of the work.
Each line is one query. PostgreSQL owns the returned bodies.

| File | Stage |
|---|---|
| [start.jsonl](../lessons/start.jsonl) | At the start of each session. Where the work runs, lessons first, verification posture. |
| [plan.jsonl](../lessons/plan.jsonl) | Before the first edit or fanout. Existing behavior, architecture, state, decomposition. |
| [build.jsonl](../lessons/build.jsonl) | Before you write code. Naming, structure, refusal, language and design rules. |
| [prove.jsonl](../lessons/prove.jsonl) | Before you write a test or report work as done. Evidence, boundaries, live proof. |
| [ship.jsonl](../lessons/ship.jsonl) | Before a commit, push, pull request, issue, or deploy. Prose, cleanup, branches. |

1. Read `start.jsonl` at the start of each session.
2. Read each other file when the work reaches its stage.
3. Submit every line of a file unchanged to `xd://lessons`, once per task.
4. Check every requested ID within its stated family.
5. Read every returned body before you start that stage.
6. Give workers the complete bodies of their stages, inline or through a shared packet.
7. Stop if any response fails to parse as one successful page, a requested family/ID is missing, or a body cannot be read in full.

Apply each lesson when its trigger matches the task.
Retrieval does not reopen parked work or expand the assignment.
Folder-specific instructions, including the Pulse interaction rules, still apply.
Read the current roadmap, architecture, and evidence before implementation.
Historical source gates do not override those documents.

Each line uses the same format as Multistock.
No Markdown extraction, route selection, or argument construction is required.
The agent executes these queries; the filenames alone do not start a background service.
When authoring stage files, keep each line's response below 26,000 bytes and remeasure affected lines whenever a lesson body changes.
This is a packing rule, not a registry limit or proof that a page arrived whole.
Keep each family-and-ID pair once in a file. One lesson can be in more than one file.
The stage is in the file name, not in the line, because `stage` is a filter of the `lessons` organ.

The five stage files hold 267 distinct lessons across `lessons/*.jsonl`.
They leave out 9 lessons that do not apply to this repository:

- Project lessons 70, 130, and 338 and coding lesson 98 describe code or a Windows host that no longer exist.
- Project lesson 76 records an event, not a rule.
- Coding lessons 165, 166, 167, and 331 belong to the Godot client in `solarisael/athanor-godot`.

These lessons stay in PostgreSQL.

Coding lessons 161, 162, and 463 were already unavailable.
The earlier map records approved replacement guidance in 215, 257, and 260.
The cutover also finds no coding records for 216, 341, or 375.
Those references concern disposable transition data and the parked Godot client.
They remain unresolved and do not appear in executable queries.
If work requires their missing guidance, stop and resolve that prerequisite.
The [historical map](./history/2026-10-14-lesson-map.md) preserves the previous routes and source gates.

### Reading and checking shell pages

A shell display is a preview, not a JSON document. If only the display cut a line, read the indicated artifact in `:raw:N-M` ranges.
When there are two notices, the outer display artifact can contain stdout that was **already cut** by the command.
If the pipe, redirected file, or recovered artifact does not parse as one successful page with the requested family and IDs, stop.
In OMP eval, fetch the **same** argument: `const {text} = await tool.lessons(JSON.parse(line))`.
Parse `text` there, check the family and IDs again, and save `text` directly to a `local://` file to read the bodies in raw ranges.
Do not lower the limit or split the query. If you cannot recover all the bodies, report the file and line; do not start the stage.

To audit the stage files, run this from the repository root **in OMP's Bash tool**, not in a child `/bin/bash` or an eval cell:

```bash
. scripts/check-lesson-pages.sh > local://lesson-shell.sha256
```

The check submits each line unchanged, parses the redirected bytes, and refuses a failed page, mismatched family or IDs, an empty body, or a repeated family/ID pair within a file.
A shortened but nonempty body can pass those checks. Each success records `file:line` and the SHA-256 of the **entire stdout**. To check the body bytes too, compare with the programmatic path from the same root and unchanged registry, in OMP's JS eval:

```js
await sh("set -o pipefail; . scripts/check-lesson-pages.sh | cmp local://lesson-shell.sha256 -")
```

Require both commands to succeed. The eval path alone does not test the Bash tool, and the receipts do not replace reading the bodies.

**Upstream ([#81](https://github.com/solarisael/the-athanor/issues/81)):** OMP 19.4.0's [`BashTool.#shellCommands`](https://github.com/can1357/oh-my-pi/blob/b28a3d938dfc2dc51a94c4e068e7f5041f77379a/packages/coding-agent/src/tools/bash.ts#L1175-L1181) omits `programmatic: true` on the inner call. `wrappedExecute` spills and decorates the result, then `renderToolResult` writes the preview to stdout with status 0. Set the flag on the inner call; leave the outer display limit alone.
**Reproduce:** `git show 9f53390:lessons/plan.jsonl` restores the original queries. On line 1, the pipe and redirect each received 40,787 bytes and `jq` failed on line 319; direct eval returned 75,324 valid JSON bytes. Pass the saved JSONL path to the checker without repacking it.

## First parent edit

A House parent checks the destination of an `edit` or `write`, even when its session starts outside the checkout.
The first proposal for a project with a `lessons/` directory changes no files.
The adapter reads the `start`, `plan`, and `build` pages and adds the complete packet to the next model request.
Retry the proposal after reading the packet.
If the outgoing request lacks the complete text, the retry cannot change the file.
Each checkout needs its own delivery. A new conversation or a restart needs a new delivery.
This check does not monitor shell commands.

## Worker context

Use OMP's native `task` to start a worker. OMP resolves the project from the worker's working directory using the same finder as lesson evaluation. See [Familiar role lessons](#familiar-role-lessons) and [task notebooks](../USAGE.md#work-with-task-notebooks).

## Choose the store

| Kind | Use it for | Required boundary |
|---|---|---|
| `coding-lesson` | Transferable engineering or process rules | Should remain correct in another repository using the same tools |
| `project-lesson` | Rules, constraints, and decisions owned by one project | Requires a stable project key |
| `writing-lesson` | Durable prose, register, voice, and taste rules | Describes when the preference should shape writing |
| `design-lesson` | Reusable design-system taste and rationale | Names the design system whose catalogue entries the rule governs |
| `audio-lesson` | Reusable speech and audio-pipeline rules | Names the pipeline condition and observable result |
| `memory` | An event, decision, realization, or thing that happened | Preserves retrieval-bearing context rather than an abstract rule |

Use this test:

- "Would this still be correct in another repository using the same tools?" -> coding lesson.
- "Is this true because of this repository's architecture, client, deployment, naming, or history?" -> project lesson.
- "Did this happen?" -> memory.

## Coding lesson contract

Write coding lessons through `remember` with `kind: "coding-lesson"`.

| Field | Meaning |
|---|---|
| `title` | Stable, short lesson name |
| `body` | The action, boundary, and reason |
| `shape` | Compact retrieval taxonomy such as `process`, `testing`, `naming`, `tooling`, `security`, or `refusal` |
| `scope` | `"house"` or the caller's room key; omitted scope defaults to `"house"`. `"shared"` is refused (`crates/hearth/src/remember.rs:326-335`). |
| `project` | Optional project label or provenance; it does not make a coding lesson project-exclusive |
| `proofPattern` | Observable evidence that the rule was followed |
| `triggerContext` | The operation, uncertainty, or decision boundary used to retrieve the lesson |
| `voice` | Optional originating craft voice; not model selection |
| `tags` | A few specific technologies, operations, or failure modes |

Example:

```json
{
  "title": "Verify archive layout from the extracted artifact",
  "body": "A bundle is not verified by inspecting its build script. Build it, extract it into a clean temporary directory, and invoke the documented command from the documented working directory.",
  "kind": "coding-lesson",
  "shape": "testing",
  "scope": "house",
  "project": "the-athanor",
  "proofPattern": "The generated archive is extracted; required paths are asserted; the documented verifier exits successfully from the adapter directory.",
  "triggerContext": "Changing packaging, installers, archive layout, or release instructions.",
  "tags": ["release", "archive", "installer", "artifact"]
}
```

## Project lesson contract

A project lesson belongs to one project rather than transferable craft. Write it through `remember` with `kind: "project-lesson"` and a stable `project` key.

Example:

```json
{
  "title": "Preserve legacy validation boundaries",
  "body": "Treat uncertain legacy behavior as a validation question against the existing systems and their data. Do not invent compatibility rules from table names.",
  "kind": "project-lesson",
  "project": "example-project",
  "proofPattern": "The implementation or decision cites observed legacy behavior, data, or an explicit stakeholder answer.",
  "triggerContext": "Inferring behavior while adapting a legacy flow.",
  "tags": ["legacy", "validation"]
}
```

A coding lesson with `project` set remains a coding lesson. The project label improves provenance and general recall; it does not convert a global craft rule into a project-only constraint.

## Writing, design, and audio lessons

Writing lessons preserve a specific prose decision and its retrieval context. Avoid vague instructions such as "write better." Name the register, sentence behavior, humor mechanism, or prohibited shape.

Design lessons preserve reusable design-system taste: why a token, component, contract, or guideline is shaped the way it is, and when the rule should govern new work. Bind each one to a named design system. The catalogue itself is read through the `design_doc` organ and written through `design_doc_write`; a design lesson refers to those entries rather than replacing them.

Audio lessons preserve reusable pipeline behavior such as model choice, preprocessing, pronunciation, pacing, loudness, or export boundaries. Include the observable audio property that proves the rule.

## Importing skills and workspaces

The Athanor can absorb `SKILL.md` files, agent rules, postmortems, snippets, governance, and framework notes. Import the semantics, not the file count.

For each source rule, determine:

1. when it applies and should be retrieved;
2. what the agent should do or avoid;
3. what evidence proves compliance;
4. whether it is transferable, room-specific, or project-bound;
5. which original source remains authoritative.

A good import prompt is:

> Read these skill and governance files. Extract only rules that still apply to the current tools and environment. Split compound instructions into independently retrievable lessons, preserve important boundaries, reject obsolete or contradictory advice, and show the proposed lessons, projects, scopes, retrieval contexts, proof patterns, and sources before storing them.

Import in bounded batches. Deduplicate by meaning, preserve source provenance, and test representative retrieval before continuing. A smaller set of atomic lessons retrieves better than copied documents with overlapping language.

Generic workspace import profiles can map:

- governance to project lessons and policies;
- reusable methods to canonical skills or coding lessons;
- project-specific conventions to project lessons;
- living facts to typed source documents and memories;
- deliverables to authoritative artifacts;
- local, temporary, or archived material to exclusion rules.

The original source remains available for exact evidence unless the operator performs a verified authority cutover.

## Retrieve and enforce lessons

Use the `lessons` organ when durable guidance matters to the current decision. Apply the smallest useful filter for the task.

### Clean-core checks in OMP

OMP checks the proposed text before an edit, write or shell command. PostgreSQL matches the room and House lessons against the tool, file and project. A matching `block` stops the tool and shows the lesson number, title and text. A `remind` notice does not stop the tool. A session cooldown suppresses repeat notices and ledger rows, not blocks.

The file determines the project, even when OMP starts in another directory. Use a single project slug in `.athanor-project` to override the repository name. `ATHANOR_PROJECT` takes precedence. Start a new session after you change a project marker.

The guard is not an access control. Vault has no lesson ledger. If the Host cannot answer, the tool can still run. The checks use public OMP hooks and do not change OMP's internal rule manager.

### Legacy automatic delivery in OMP

The Host reads the lesson registry for each turn (`crates/host/src/server/context_session/delivery.rs:1-166`).
Manual queries still find lessons outside the current mode.

Presence receives `"lessons": []` (`crates/host/src/server/context_session/assembly.rs:582`).
Pinned and contextual lesson directives are no longer injected into Presence.
Instead, `LessonPlan` emits native OMP TTSR guard `rules` only, built from lessons carrying the `ttsr-approved` tag.

Use one or more exact mode tags to bind a guard to specific Recall modes:

| Tag | Resolved mode |
|---|---|
| `recall-mode:work` | Magus |
| `recall-mode:conversation` | Bard |
| `recall-mode:mixed` | Paladin |
| `recall-mode:quiet` | Rogue |

An unknown `recall-mode:` value excludes the lesson and produces a warning.

Mode filtering follows these exact rules (`delivery.rs:107-166`):

- **`Conversation` and `Quiet`**: disarm all engineering-family (`coding`, `project`, `design`) triggers and all untagged (`modes.is_empty()`) triggers. Only non-engineering triggers explicitly tagged for that mode stay armed.
- **`Mixed`**: keeps engineering-family triggers only on `tool` and `tool:*` scopes and strips `text` scopes so prose conversation is not interrupted. An engineering trigger with no remaining tool scope is dropped.
- **`Work`**: admits untagged triggers and `recall-mode:work` triggers across all declared scopes.

Workers stop after planning and receive native guards for the resolved mode; their role lessons remain separate.
When a parent resolves `Auto` mode differently during preparation, `LessonPlan::corrected_rules` updates the active rules for that turn.

### Tool scopes in clean-core

`update_lesson` accepts `text`, `tool`, `{"named_tool":"worker_notebook_append"}` and
`{"named_tool_path":{"tool":"edit","glob":"**/*.{ts,tsx,wgsl}"}}` in `trigger_scope`.
A path scope requires both the exact tool name and a matching path. A missing
path never matches it. Windows separators are normalized to `/` for matching.
If `language_keys` is set, the file must also match one of those keys.
A new extension filter does not install an AST grammar.

### Legacy native guards

Trigger fields are reviewed TTSR authoring data. A lesson enters native OMP enforcement only when its tags include `ttsr-approved`.

The Athanor adapter loads approved rules into the active native `TtsrManager`. OMP owns matching, interruption, reminder injection, and retry.

Use OMP `/omfg <complaint>` to author a new guard from an observed offense. Review positive and ordinary negative examples before approval.

## Familiar role lessons

OMP passes the subagent definition name to `prepare_context`. Every subagent gets `familiar-role:shared` coding lessons. The names below also select a specialist tag. `scout`, `smol-scout`, `executor`, `smol-executor`, `tester`, `verifier` and `builder` work as role names. Other names, including room clones, select only the shared coding tag. Matching ignores ASCII case and surrounding whitespace.

| Role tag | Familiars |
|---|---|
| `familiar-role:scout` | `cisma-kitten`, `faro-dragonling`, `caliper-fledgling` |
| `familiar-role:executor` | `sutura-kitten`, `talha-dragonling`, `kerf-fledgling` |
| `familiar-role:tester` | `tempera-kitten`, `crisol-dragonling`, `burr-fledgling` |
| `familiar-role:verifier` | `prumo-kitten`, `fiel-dragonling`, `plumb-fledgling` |
| `familiar-role:builder` | `forja-kitten`, `lavra-dragonling` |
| Shared tag only (dynamic) | `<room>-kitten` or `<room>-fledgling` for any valid `RoomKey` |

Put these tags on coding lessons in the room or the commons. When OMP finds a project, its project lessons join the selection. The Host interleaves these groups and includes whole lessons with IDs within the byte budget. It does not add personal memories or archived turns. Quiet mode, Vault, and an empty selection give the worker no context, not a failed wake.

This table is a routing index only. The lesson bodies stay in PostgreSQL.

| Tag | Lesson IDs (2026-10-14) |
|---|---|
| `familiar-role:shared` | 175, 468, 558, 562 |
| `familiar-role:scout` | 203, 204, 556 |
| `familiar-role:executor` | 557 |
| `familiar-role:tester` | 155, 215, 560, 561 |
| `familiar-role:verifier` | 561, 563, 564 |
| `familiar-role:builder` | 215, 559 |

## Updating lessons

`update_lesson` revises one coding, project, writing, or design lesson in place. `audio-lesson` is not yet supported by `update_lesson`.

The request envelope is `{ kind, id, expectedTitle, patch }`. The guard requires:

- the exact lesson kind and numeric ID;
- the exact current title in `expectedTitle`;
- at least one explicit replacement field inside `patch`.

Omitted patch fields remain unchanged. The row ID remains stable. The Host applies changes on the next new turn.

Coding and project lessons accept `project`. Use `clearProject: true` to write SQL `NULL`. The fields are mutually exclusive.

Update a lesson when its rule keeps the same identity but its wording or typed metadata changes. Cross-store fields are refused.

## Deleting lessons

`delete_lesson` permanently deletes exactly one coding, project, writing, or design lesson. `audio-lesson` is not yet supported by `delete_lesson`. It requires the numeric ID and exact current title.

Use deletion for an obsolete rule that should no longer remain recoverable in the active lesson store. For consolidation, update and verify the surviving lesson first, then delete the redundant row.

Deletion is not a bulk-cleanup mechanism.

## Verifying an import

After importing lessons:

1. Retrieve several distinctive shapes.
2. Retrieve project names and exact lesson titles.
3. Confirm `house` and room scopes.
4. Confirm project-only constraints did not become global craft.
5. Inspect proof patterns and trigger contexts.
6. Confirm copied prose became actionable atomic rules.
7. Confirm the original source path remains available where exact evidence matters.
