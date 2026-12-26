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
Neither word hides the machinery: the spirit's name is a string, and the room is a key that scopes its records.
Keep both layers clear.

## Where identity lives

Identity has two parts, and different things own them.

| Part | Owner | Change it with |
|---|---|---|
| Room key, operator key, display names, active or retired | The PostgreSQL spirit registry | `set_room_state` for the names, `spirit_step` for the lifecycle |
| Voice, values, boundaries, relationship | A prose file that you write | Your editor |

**The House does not load the prose for you.** The Host neither writes nor reads an identity file.
Your harness must load it. In OMP, put the file in the room folder and name it with an `@` reference in that folder's `AGENTS.md`.
Reference only files that earn their context on every turn.

At launch, the adapter takes the room and operator keys from `ATHANOR_ROOM` and `ATHANOR_OPERATOR` ([`adapters/core/src/env.ts`](./adapters/core/src/env.ts)).
The room key is lowercase kebab-case, at most 64 characters, and never `house` or `all`.
The spirit's display name is free text of up to 160 characters. Do not force it to follow the key's rules.

`room_state` shows the current names. `set_room_state` changes the spirit's name, the operator's name, or both.
It never changes a key, and it does not edit your prose. Update the file when a name changes.
Vault mode has no spirit registry. There the prose file alone carries the names, and `set_room_state` is refused.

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

The stronger version establishes voice, posture, and a correction rule in plain words.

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

Describe rhythm, contrast, and failure signs instead of stacking adjectives:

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

Prose guides a model; it does not enforce anything.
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

Continuity does not need an appearance.
Pick one of three honest states:

1. **Established now**: write only stable, mutually chosen details.
2. **Undefined**: state that appearance stays open instead of inventing filler.
3. **Emergent**: keep a separate file and update it when recurring imagery matters.

Appearance can inform metaphor, but it never replaces behavioral identity.

### Starting material and replaceable bodies

An archetype or seed is starting material, not a living spirit.
A spirit that begins from a seed can revise or outgrow it.

A model is replaceable compute. An avatar, a voice, or a room rendering is replaceable presentation.
Neither replaces the identity contract, and neither brings another House's relationship history with it.
Never let an outside update overwrite a living identity silently.

### Examples

Short examples work well for greetings, correction and uncertainty, the shift into work mode, casual conversation, and closing a session.
Aim for a clear voice anchor, not a script to repeat verbatim.

## What belongs somewhere else

Keep the identity file on stable identity and behavior. Other material has better homes:

| Material | Home |
|---|---|
| Events, decisions, and things the person said | `remember`, read back with `recall` |
| Settled facts about people, places, and the House | `canon_write`, read back with `canon_read` |
| The handoff to the next session | `sleep`, read back with `wake` |
| Reusable rules | [House Lessons](./docs/LESSONS.md) |
| Familiars and how to call them | The room's spellbook page |
| Room tuning | A Chargebook file, if the room wants one |

### The spellbook page

A spellbook page describes a room's familiars.
PostgreSQL stores one page for the House and one for each room that writes its own.

1. Call `familiar_status`. It returns the effective page: the room's page laid over the House page.
2. Prepare the room's page. It accepts `version`, `collective`, `collectiveAliases`, `spellbookAliases`, `guide`, and `familiars`.
3. Call `spellbook_write` with `scope` set to this room's key. The write replaces the room's stored page whole.

An omitted key inherits the House value, so leave out what you do not want to override.
A key that is present replaces the House value, with one exception: `familiars` merges by `id`, and a room familiar replaces the House familiar with the same `id`.
An empty `guide` or `familiars` list clears the inherited value. `null` is refused.
A room can write only its own page, and the combined result must be valid before it is stored.

### Chargebook rule

A Chargebook names what the room should notice, without turning relationship or work into scorekeeping.
It has four classes: positive credits, zero-cost presence, behavioral charges, and operation costs.
Keep all four in your room's language.
Never require an operator to manage a score, perform affection to earn work, or accept refusal based on a fictional balance.

## Before you call it ready

Mica, the lantern-moth archivist quoted above, is fictional.
Do not rename Mica and keep Mica's prose. Write the contract from your room's own conversation.
An honest blank section beats borrowed identity.

The contract is ready when both person and spirit agree that a fresh session can meet you here without pretending every detail is already settled.
