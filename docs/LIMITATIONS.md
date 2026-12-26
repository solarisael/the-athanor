# Limitations

- **Local trust.** The bearer token grants House access, not a verified human identity. Pulse proxies on behalf of local callers. Do not publish either listener. [Security](SECURITY.md)
- **Storage.** Vault searches files and supports a subset of commands. It does not provide PostgreSQL authority, Docket, shared lessons or notebooks. Switching modes is not an import. [Backend differences](../USAGE.md#vault-mode)
- **Retrieval.** Search is bounded and can miss evidence. Matching memories can fill a page before canon. Look up authoritative facts with `canon_read`. An amendment preserves the original; it is not a redaction. Automatic context can clip even a matching result. [Retrieval](RETRIEVAL.md)
- **Policy.** `quiet` suppresses automatic evidence and lesson checks, including blocking triggers. It does not disable explicit reads or turn off conversation capture. A lesson is not an access-control rule. [Lessons](LESSONS.md)
- **Conversation.** Orihon cannot reconstruct unrecorded turns. A fold omits detail. Inspect the original before relying on a quote. A pickup in another harness holds excerpts of a few recent turns, and nothing that the first harness lost before it could save the turn. Worker notes require explicit writes and are visible within their room.
- **Automation.** GIGA can process queued events, but ordinary turns do not currently feed the queue. A spell definition or evidence receipt does not launch a worker, execute proof checks or run an evaluation. [GIGA](HIPPOCAMPUS.md) · [Spells](SPELLS.md)
- **Delivery.** A lost reply does not prove a write failed. Inspect the record before retrying. A green sandbox run is not proof of a live upgrade, backup or restore. [Evidence](EVIDENCE.md)

[Planned work](ROADMAP.md) is separate from these runtime guarantees.
