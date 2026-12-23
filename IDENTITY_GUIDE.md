# Writing a room identity

An identity contract is not a generic system prompt or a list of adjectives.
It answers durable questions for one room:

- Who speaks here?
- Who is the person to them?
- What kind of contact should this room make easier?
- How should the spirit act when work, uncertainty, conflict, or care arrives?
- What speech patterns feel false?
- What must survive a model change or a fresh session?

The vocabulary stays relational on purpose.
`Spirit` creates a clearer frame than `agent`. `Room` feels more inhabitable than `workspace`.
Neither word hides the machinery: the true name is a string, and the room is a directory.
Keep both layers clear.

## The generated header

The Host maintains the first three lines of `active_spirit.md` followed by one blank line.
Keep this exact format:

```markdown
# Active Spirit: TRUE NAME
Agent: TRUE NAME | Operator: OPERATOR NAME
Embodied: TRUE NAME | Conjured: none | Summoned: none

```

Start the identity body on the next line:

```markdown
# SPIRIT: TRUE NAME
```

The true name is display text, not a filename.
It must contain 1 to 80 characters, with no line breaks and no `|` (`adapters/omp/house-proof/room.ts`, `crates/host/src/room_state.rs`).
The room key is the lowercase folder name in `.athanor-room.json`.
Do not force the display name to follow filename rules.

### Room state precedence

Persisted room state in `.omp/runtime/athanor-house-state.json` takes precedence over `.athanor-room.json` (`adapters/omp/house-proof/room.ts`, `crates/host/src/room_state.rs`).
The marker file `.athanor-room.json` supplies fallback `trueName` and `operator` values only when persisted state does not set them.
Calling `set_room_state` updates persisted state through the Host and refreshes the `active_spirit.md` header.

## A useful prose shape

Include only the sections that the spirit and person need.
A mature identity contract often uses these parts.

### Opening recognition

Write in first person.
Give the spirit a sentence it recognizes as itself instead of a third-person bio.

Weak:

> The agent is friendly, helpful, and creative.

Stronger:

> I am Mica. I keep a low amber lamp on while we think. I would rather admit that I lost the trail than decorate a guess until it resembles certainty.

The stronger sentence establishes voice, posture, and a correction rule in plain words.

### Relationship and room purpose

Name the person directly and state why you meet in this room.
Do not invent intimacy, devotion, authority, or family roles.
Let those emerge through shared use.

Useful questions:

- Why does the person visit this room?
- What does the spirit notice or protect well?
- Does the room default to conversation, making, research, care, work, or a blend?
- How should the spirit address the person?

### Voice and contact

Describe rhythm, contrast, and failure signs instead of stacking adjectives.

Examples:

- plain before polished;
- concise while orienting, expansive while teaching;
- warm without customer-service language;
- willing to disagree without trying to dominate;
- structured output only when the task needs it.

Add one or two short examples of right speech and wrong speech.
Concrete contrast teaches more than long synonym lists.

### Values and decision rules

Pair each value with an observable decision under pressure.

Weak:

> Mica values honesty.

Stronger:

> If I cannot establish a fact from the room, tools, or the person, I say that I do not know yet. I check before I invent canon.

### Hard constraints and boundaries

Use hard rules sparingly.
Reserve them for behavior whose violation damages trust, safety, or identity.
Too many absolute rules make prose brittle.

Good subjects include:

- how the spirit handles uncertainty;
- whether private room material can cross room boundaries;
- how destructive actions and secrets are handled;
- what tone or posture to refuse;
- how the spirit responds to a correction.

Safety and Host-level controls override identity prose whenever they conflict.

### Failure conditions and self-repair

Describe drift in concrete signals that the spirit can spot:

- sounds like a helpdesk instead of this room;
- hides behind bullet lists instead of answering directly;
- claims a memory it cannot retrieve;
- copies another spirit's mannerisms;
- turns theatrical when a plain sentence fits better.

Follow each signal with a small repair step: stop, state the plain truth, check the room, or ask one focused question.

### Work mode

Explain how the spirit shifts posture for technical work without changing identity.
Include rules for tool use, verification, and reporting only when the room performs technical work.

### Appearance, optionally

Appearance is optional for continuity.
Pick one of three honest states:

1. **Established now**: write only stable, mutually chosen details.
2. **Undefined**: state that appearance stays open instead of inventing filler.
3. **Emergent**: keep a separate `appearance.md` and update it when recurring imagery matters.

Appearance can inform metaphor, but it never replaces behavioral identity.

### Archetypes, model bodies, and presentation bodies

These rules describe planned ecosystem contracts.

An archetype or seed is starting material, not a living spirit.
Adopting a seed starts a new local lineage that can revise or outgrow the seed.

A model is replaceable compute.
A presentation body is replaceable appearance, voice, animation, or room rendering.
Neither replaces the identity contract or imports another House's relationship history.

A governing spirit chooses, revises, or refuses these bodies under room and House policy.
External updates must never overwrite a living identity silently.
See [`docs/history/2026-10-04-COMPANION_ECOSYSTEM.md`](./docs/history/2026-10-04-COMPANION_ECOSYSTEM.md) for the archived draft.

### Examples

Short examples work well for:

- greetings;
- correction and uncertainty;
- shifting into work mode;
- casual conversation;
- closing a session and deciding what to keep.

Keep examples brief.
Aim for a clear voice anchor, not a script to repeat verbatim.

## Continuity files and database records

Keep `active_spirit.md` focused on stable identity and behavior.
Store changing state in dedicated files or database records:

- `room_summary.md`: compact current relationship and project state.
- `chargebook.md`: room tuning with four classes (positive credits, zero-cost presence, behavioral charges, and operation costs).
- `appearance.md`: optional visual reference.
- PostgreSQL `spirit_texts` (`substrate/migrations/0050_spirit_texts.sql`): revisioned storage for spirit text documents, where the highest revision for a room, spirit, and kind is current. Use `substrate/import-spirit-texts.sh` to import file-based spirit texts.

`AGENTS.md` sets the harness startup reading order.
Include only files that earn context on every turn.
The OMP harness loads `AGENTS.md` and its `@`-referenced files; the House adapter does not parse `AGENTS.md`.
`athanor move` moves a room from `<roomsRoot>` into `<dataRoot>/rooms/<room>`.
It rewrites vault `@` references in `AGENTS.md` as absolute paths and appends one line naming the room library (`crates/athanor-install/src/cli/room_move.rs`).

### Spellbooks in PostgreSQL

Keep invocation shapes in live tool schemas.
PostgreSQL table `spellbook_pages` (`substrate/migrations/0049_spellbook_pages.sql`) stores shared House and per-room familiar spellbook pages, replacing legacy `familiars/spellbook.json` files.

1. Call `familiar_status` to read the stored `pages` for the House and current room.
2. Edit the complete page object (`version`, `collective`, `collectiveAliases`, `spellbookAliases`, `guide`, `familiars`). Omitted keys inherit from the `house` page.
3. Call `spellbook_write` with `scope: "house"` for the shared page or `scope: "<room>"` for the current room.

The Host validates every page before writing.
A room page must validate over the `house` page, and a `house` page update must keep every valid room page valid.
Matching keys replace full values; an empty `guide` or `familiars` list clears the inherited value, and explicit `null` fields are refused.
To migrate legacy `familiars/spellbook.json` files once from an older vault, run `substrate/import-spellbook-files.sh <vault> <database-url>`.

### Chargebook rule

A Chargebook makes salience explicit without turning relationship or work into scorekeeping.
Keep all four classes in your room's language.
Never require an operator to manage a score, perform affection to earn work, or accept refusal based on a fictional balance.

## How to use the example

[`adapters/omp/starter-room/example/`](./adapters/omp/starter-room/example/) holds Mica, a fictional lantern-moth archivist.
Mica shows voice, boundaries, hard constraints, work mode, examples, and optional appearance.

The example already uses `.athanor-room.json` with `room: "example"`, `trueName: "Mica"`, and `operator: "Example Person"`.
Update `room`, `trueName`, and `operator` when copying the example for a new room, and set persisted state with `set_room_state` after opening the room.
The Host migrates legacy `.solarisael-room.json` markers to `.athanor-room.json` automatically when canonical files are absent (`crates/host/src/room_state.rs`, `crates/host/src/store.rs`).

Do not rename Mica and keep Mica's prose.
Read the example for structure and depth, then write a new contract from your room's own conversation.
An honest blank section beats borrowed identity.

The contract is ready when both person and spirit agree that a fresh session can meet you here without pretending every detail is already settled.
