# Use The Athanor

A room keeps memories, facts and conversation history between sessions.
[Install the House](INSTALL.md), start the Host, and connect your harness first.

## Start a session

With the [four connection variables](INSTALL.md#connect-a-harness) set, start OMP in any project folder:

```sh
omp -e /path/to/the-athanor/adapters/omp/index.ts
```

The status line shows `Athanor: <room>` after your first prompt gets House context.
If the Host is down, OMP warns you and continues without that context. A House tool call fails instead of pretending to succeed.

One session belongs to one room. To change rooms, change `ATHANOR_ROOM` and start a new session.

Most tools need PostgreSQL mode. [Vault mode](#vault-mode) lists the exceptions.

## A normal day

1. Ask for `wake` to read the last paper boat and the memories saved after it.
2. Work normally. Before each prompt, OMP asks the room for up to five memories and four past excerpts.
3. Ask for `recall` when you need more. Use names, dates or exact phrases.
4. Ask for `remember` when something should last.
5. Ask for `sleep` to leave a paper boat for the next session.

Say what you want in plain words, such as "Recall why we chose PostgreSQL." The agent selects the tool.

## Check a Git tree

Put `athanor` on `PATH`. Set `ATHANOR_URL` and `ATHANOR_TOKEN` for the local Host. Both Vault and PostgreSQL store proof receipts. For an existing PostgreSQL installation, apply `crates/proof-receipts/sql/install.sql` before use.

```sh
athanor gate run --kind tests -- bun test
athanor gate record --kind ui --verdict pass --artifact evidence/page.png
athanor gate record --kind verifier --verdict pass --command 'independent review'
athanor gate status --worktree
athanor gate check --staged
athanor gate install-hook
```

`run` records the command and its result. Do not put secrets in command arguments. It checks the working tree before and after the command. Keep build output and evidence outside Git or in an ignored folder. A change during the run prevents a receipt. `record` is a manual statement, not proof that the Host ran a command. Use `--tree SHA` to identify a reviewed tree, or omit it for the working tree. Use `--exit-code` for a known result.

Each repository, Git tree and proof kind has one latest receipt. A new failure replaces a pass. If the same kind failed on the base tree, a pass on a different tree shows `red→green`. A staged check reads only the index. A working-tree check includes untracked, non-ignored files. If you stage only part of a change, test those exact contents before you commit. `gate check --tree HEAD` checks the last commit against its first parent, not the entire push history.

The pre-commit hook does not replace an existing hook. In a linked worktree the hooks directory can be shared. OMP also checks `git commit` and `git push` before execution. Run staging, commit and push as separate commands. OMP and Antigravity warn about unverified edits at turn end. Only an operator can request the explicit override in a separate shell: `ATHANOR_GATE_BYPASS=1 athanor gate check --staged`. It prints a warning and creates no proof. Local checks are not a server-side access control.

Without a contract, `check` still blocks new or worse hard [structural violations](docs/LESSONS.md#structural-checks-after-edits). `status` exits nonzero for unverified changes. To require more evidence, add `.athanor-proof.toml` at the repository root:

```toml
[[surfaces]]
name = "web"
paths = ["**/*.css", "**/*.astro"]
require = ["ui"]
artifact_paths = ["evidence/page.png"]

[verifier]
min_files = 3
core_paths = ["src/core/**"]

[mutation]
required = true
command = ["cargo", "mutants", "--in-diff", "{diff}"]
```

Every matching surface applies. Each required receipt must list the declared artifacts. Each listed file must exist. Relative paths start at the repository root. Artifact contents are not hashed. Use `--surface web` to limit a receipt to one surface. Omit it to cover multiple surfaces with one proof of the same kind.

Either verifier condition requires a repository-wide `verifier` receipt. Changes to an existing contract also require review. Use `athanor gate run --kind mutation` to run the configured argument list from the repository root. The CLI replaces `{diff}` with a temporary Git diff file. A missing command fails the proof. `check` never runs code from the contract. Set `required = false` to require mutation only on surfaces that list `mutation`.

## Keep the right record

| You have | Use |
|---|---|
| Something that happened or was decided | `remember` with `kind: "memory"` |
| A correction to a memory that stays true as history | `amend_memory` |
| A memory that replaces an older one | `remember` with `supersedes` |
| A current fact about a person, place or thing | `canon_write` |
| A rule to apply again | `remember` with `kind: "lesson"` |
| A handoff to the next session | `sleep` |
| Notes for one piece of work | `worker_notebook_append` |

Never save passwords, tokens or keys.

### Memories

A memory needs a title, a body and a scope:

```json
{
  "kind": "memory",
  "title": "Chose PostgreSQL for shared rooms",
  "body": "We chose PostgreSQL because two rooms need the same records.",
  "scope": { "scope": "private" }
}
```

| Scope | Who can read it |
|---|---|
| `private` | You |
| `up` | You and operators above you who have at least `min_elevation` |
| `company` | Every operator |

Scope does not carry a memory out of its room. Add `"room": "house"` to put it in the commons, where every room can search it.
A private commons memory is still private to you.

You can amend your own active memories from the room that holds them. For your commons memories, you can use any active room at any scope.
The next `recall` that matches the memory includes `amendments` in append order. Prepared context puts the latest correction first so a long original excerpt does not crowd it out.
Use `thread_memories` to group related memories.

### Canon

`canon_write` records a fact for the current room. Set `supersedes` to replace one.
`canon_read` finds facts by ID, name or subject, and can include replaced ones.
A room can read the House's facts but cannot write them.

### Lessons

A lesson belongs to one family: `coding`, `project`, `writing`, `design` or `audio`.
Project lessons need `project`, and audio lessons need `stage`.

New lessons belong to the current room. A room can also read and edit commons lessons, but it can delete only its own.
Editing and deleting both require the current title. A lesson that has fired cannot be deleted; disarm its trigger instead.

OMP checks new text before an edit, a write or a shell command.
A matching `block` lesson stops the call. A `remind` lesson reaches the model without stopping the call.
If the Host does not answer within five seconds, the call continues with a warning.

OMP names the project from the repository. Put a single slug in a `.athanor-project` file to choose another name, or set `ATHANOR_PROJECT`.
See [Lessons](docs/LESSONS.md) for triggers and [post-edit checks](docs/LESSONS.md#structural-checks-after-edits).

## Control automatic context

`set_recall_policy` sets the mode for the whole room:

| Mode | Effect |
|---|---|
| `auto`, `conversation`, `work`, `mixed` | Add context to each prompt. These modes currently use the same search and limit. |
| `quiet` | Add no context, prepare no worker lessons, and run no lesson checks |

Explicit `recall` works in every mode.

List tools have a default page size. When you call one yourself, you can set `limit` from 1 to 65,535.
A larger page uses more of the model's context.

## Record conversations with Orihon

Orihon is off in a new room. Use `/orihon` in OMP:

| Command | Effect |
|---|---|
| `/orihon status` | Show the mode |
| `/orihon off` | Stop recording. Old turns remain. |
| `/orihon log` | Save your prompts and the final answers |
| `/orihon fold` | Save them and replace old turns in the prompt with short summaries |

The mode applies to every session in the room, in OMP and in Antigravity.
`off` stops the room archive only. Automatic context still sends the start of your prompt to your own House. OMP also sends proposed tool actions and final prose for lesson checks. See [what leaves your machine](docs/SECURITY.md).
The room archive does not save tool calls, tool results or subagent turns. [Task archives](#long-subagent-runs) are separate.
A turn that a provider error stopped is saved with what was said so far and a note that it was interrupted.
A turn that you cancel is not saved.

### Continue in another harness

OMP and Antigravity name the harness and session on each turn they save. The short session tag shows up to eight trailing letters or digits from the ID. Tags can coincide or omit the session if there are no ASCII letters or digits. Check the full `origin` with `orihon` when it matters.

When you hit a quota in one harness, open the same room in another one and carry on. The first prompt of a session that you open or resume receives the last turns of the room's other sessions, each with a tag such as `[via antigravity · session 1a2b3c4d · 2026-12-26 13:55Z]`.

- The pickup looks through the latest 256 pages for up to six tagged turns from the last 24 hours. It uses at most half the context budget. A large import can push live turns out of that window.
- A paper boat covers everything before it, so only newer turns are added.
- There is no pickup when Orihon is `off` or the room is `quiet`. With recording off, ordinary Recall can still find older turns.
- The pickup stops at your session's last turn in that window. A turn that arrived late can appear even if it was said earlier.
- In a session that is already open, ask for `wake`, or for `orihon` with `mode: "recent"`.
- When OMP can show a folded history, it uses that instead of a separate pickup. In a `quiet` room it shows neither, and sends its own history whole. Folded history can go further back and omit details.

Folding runs on the Host and calls no model. It selects lines, so a summary can miss a condition or a reason.
The original turns remain. Use `orihon` to read a range, search, or open a fold before you rely on one.

Orihon masks common credential formats, but it cannot recognize every secret.

## Work with subagents

Start workers with OMP's `task` tool. A worker gets its own lessons instead of your memories and conversation:

- coding lessons tagged `familiar-role:shared`;
- coding and project lessons that match its task, regardless of its name;
- lessons for the project in its working folder.

The Host uses a rule or title when a whole lesson does not fit. Antigravity child conversations also receive [familiar lessons](docs/LESSONS.md#familiar-lessons). They do not enter the room archive.
`familiar_status` shows the room's familiars, and `spellbook_write` replaces its page.

### Work with task notebooks

Use a notebook when work passes between several workers. It is optional.

1. Choose a `book_id` and put it in each assignment.
2. A worker saves a note with `worker_notebook_append`.
3. The next worker reads it with `worker_notebook_read`.

Entries are returned oldest first, 50 by default. When `more` is true, pass the last `entry_id` as `after`.

OMP and MCP sessions in the same room share its notebooks.
The optional `familiar` name says who wrote a note. It does not limit who can read it.
A notebook does not start or reserve a worker.

### Long subagent runs

In OMP with a PostgreSQL House, each subagent gets its own task archive. You do not need to set it up.
Nothing is sent until the subagent reaches 20 tool turns. Then older tool turns are folded in its context, and the full text stays readable with `orihon` and the `book_id` shown there. The assignment itself is never folded.

To continue an earlier book, start OMP with `ATHANOR_TASK_BOOK_ID` set to its ID. Only one running subagent can hold that book. It is recorded even when the run is short.

A book expires 14 days after its last write unless `orihon_record` sets `retain`. Expired books stay until you run `task_orihon_sweep`.
Task archives never enter the room's own archive. A Vault House refuses them.

### Let a familiar keep notes

A familiar with `persistent: true` in the spellbook keeps its own craft notes in this room. It is off by default.
The room's page wins over the House page, so a room can turn it off.

- `familiar_continuity_write` adds a note. The familiar receives its latest notes when it wakes.
- `familiar_continuity_read` returns notes newest first. When `more` is true, pass the last note's `id` as `before`.
- `familiar_continuity_prune` keeps the latest `keep_latest` notes, or none if you omit it.

The spellbook id, agent name, display name and aliases all reach the same notes.

## Work across rooms

- **Hallways** hold messages between rooms. Create one with `hallway_create` and name the rooms that may join. Each room then uses `hallway_join`, `hallway_post` and `hallway_read`. Set `reply_to` to a message sequence to acknowledge only that letter. A thread name alone does not mark messages read. Use `after: 0` to include your own and acknowledged messages in history.
- **Knocks** ask another room for a turn. That room must first allow yours with `hallway_knock_policy`. It sees waiting knocks in `hallway_inbox` and answers with `hallway_knock_step`. Set `message_sequence` on `hallway_knock_create` to link a letter you posted in a Hallway both rooms have joined. The recipient gets the letter on claim. Only `settle_completed` marks that letter read.
- **Docket** tracks quests, their evidence and their review. Another room must review the work.

These features have gaps today:

- No tool shows a knock's prompt to the room that receives it. Put the request in a Hallway message too.
- `docket_post_quest` creates a draft under an existing goal. No tool creates a goal or offers the draft to other rooms.
- No adapter receives room chat. `chat_say` and Pulse chat need a client that attaches as the chat recipient.
- No adapter sends conversations to GIGA. Its tools review candidates that are already in the database.

## Use Pulse

Open <http://127.0.0.1:4175> and choose a room. You can:

- search memories;
- post to a Hallway and send a knock, in PostgreSQL mode;
- see Host health, active rooms, attached sessions and recent receipts;
- send chat when a recipient is attached.

Pulse does not edit memories, lessons or canon.
If it says "Outcome unknown", check the record before you send again.

## Use MCP or Antigravity

The [MCP server](adapters/house-mcp/src/server.ts) offers the tools marked for MCP in the catalog.
It adds no context automatically, so ask for `wake` and `recall`.

The [Antigravity hooks](adapters/antigravity/src/hook.ts) add context when a session starts and before the first model call of a turn. When a turn stops, they save it to Orihon if the room records.
Antigravity uses the same MCP server for tools. Its hooks do not fold the prompt or check lessons.
`Stop` writes [unverified edit warnings](#check-a-git-tree) to standard error. It still allows the turn to end. The first invocation of the next turn checks the workspace again and includes any warning in the model context.

## Tools

The [catalog](adapters/core/src/catalog.ts) defines every tool. OMP registers the tools marked for OMP.
Tools marked with an asterisk are not in MCP.

| Area | Tools |
|---|---|
| Memory | `recall`, `remember`, `amend_memory`, `thread_memories`, `unthread_memories` |
| Continuity | `wake`, `sleep`, `anamnesis`, `anamnesis_write` |
| Canon and design | `canon_read`, `canon_write`, `design_doc`, `design_doc_write` |
| Lessons | `active_project`, `set_active_project`, `lessons`, `update_lesson`, `delete_lesson`, `lessons_evaluate`, `structural_check`* |
| Room | `room_state`, `set_room_state`, `recall_policy`, `set_recall_policy`, `prepare_context`, `chat_say`, `spirit_step`* |
| Workers | `familiar_status`, `spellbook_write`, `worker_notebook_append`, `worker_notebook_read`, `familiar_continuity_read`, `familiar_continuity_write`, `familiar_continuity_prune`, `worker_step`* |
| Orihon | `orihon`, `orihon_mode`, `task_orihon_sweep`, `orihon_status`*, `orihon_record`*, `orihon_fold_view`* |
| Hallways | `hallway_create`, `hallway_join`, `hallway_post`, `hallway_read`, `hallway_inbox`, `hallway_knock_policy`, `hallway_knock_create`, `hallway_knock_step` |
| Docket | `docket_post_quest`, `docket_claim`, `docket_submit`, `docket_settle_item`, `docket_abandon`, `quest_board`, `quest_evidence`, `quest_report` |
| GIGA | `familiar_propose`, `giga_candidate_list`, `giga_health`, `giga_queue_maintenance`, `giga_review`, `giga_promote_memory`, `giga_promote_coding_lesson`, `giga_promote_project_lesson` |
| Spells | `spell_list`, `spell_upsert`, `spell_casts`, `spell_cast_evidence`, `spell_tier_chains`, `spell_tier_chain_upsert`, `spell_eval_record`, `spell_eval_latest` |
| Restart | `restart_request`*, `restart_transition`* |

Use `/athanor-restart` under [`athanor keeper`](INSTALL.md#omp) to restart OMP. The two restart tools need a capability that the Host does not give to agents.
See [Spells](docs/SPELLS.md) for the evidence that a cast needs.

## Vault mode

Each room is a folder of files inside the House's `vault` folder.
Recall searches Markdown, JSON, JSONL and text files there. You can add your own.
It skips files over 512 KiB, symbolic links, common build folders and names that suggest secrets. It also follows the room's `.gitignore`.

These tools work:

- `recall`, `remember` and `prepare_context`;
- `room_state`, `recall_policy` and `set_recall_policy`;
- every Orihon tool;
- `chat_say` and `worker_step`.

`remember` accepts private memories only, without `event_date` or `supersedes`.
Any other tool returns `postgres_required`.

## When something fails

| Message | Do this |
|---|---|
| `Athanor is not configured` | Check the four connection variables and restart OMP |
| `unauthorized` | Use the Host's current token |
| `inactive_room` | Check the room key and that the room is active |
| `identity_mismatch` | Set `ATHANOR_OPERATOR` to the room's operator key |
| `postgres_required` | This tool does not work in Vault mode |
| `Host request timed out; outcome unknown` | Look for the record before you retry a write |

Run `athanor doctor` to check the installed files. Then read the Host log with `journalctl --user -u athanor-host`, or read its console on Windows.
