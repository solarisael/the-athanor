# Explaining The Athanor

**[Athanor ↔ Plain Technical Term](VOCABULARY.md)** · [First session](../USAGE.md#start-a-session) · [Architecture](ARCHITECTURE.md)

A session ends. The next one needs to know which deployment worked, what changed afterward and which rules still apply. Those are different questions. The Athanor keeps their answers in different records.

## One decision across two sessions

1. In a PostgreSQL room, use `remember` to record the deployment and its evidence. Use `canon_write` for a named fact that other work should treat as current.
2. If only the rollback window changed, attach the correction with `amend_memory`. The original remains readable. `recall` returns the corrections with it. To replace a fact, write its successor instead.
3. Leave a short Paper Boat with `sleep`: what you tried, what passed and where to resume. `wake` gives the next session that handoff and recent memories. It does not replay the entire conversation.
4. If the exact exchange matters, consult [Orihon](RETRIEVAL.md#search-past-conversation). It can only show turns recorded while capture was enabled. Folds select excerpts without calling a model.

## What the model sees

The Host prepares a bounded selection, not a database dump. A search score says how well something matched, not whether it is still true. Check [canon](RETRIEVAL.md#read-canon) directly for current facts. A [GIGA candidate](HIPPOCAMPUS.md) is only a proposal.

A familiar gets shared, project and task-related lessons through `prepare_context`, not the room's personal Recall and conversation excerpts. Give it the task explicitly. Use a [Worker Notebook](../USAGE.md#work-with-task-notebooks) if another worker needs its notes.

For a local folder without shared authority, use Vault. For a persistent room with handoffs, use PostgreSQL. Neither choice makes a model infallible or makes local access a person-level login. See [limitations](LIMITATIONS.md).
