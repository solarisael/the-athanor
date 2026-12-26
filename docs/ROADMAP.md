# Roadmap

## Wave 1 — clean-core, targeting v0.8.0-rc.2

Implemented in source. This is not a release or deployment receipt.

| Change | Current contract |
|---|---|
| #162 · Commons corrections | `update_lesson` checks family, ID and current title. Commons lessons cannot be deleted through the room tool. The original operator can amend eligible `company` memories in `house-commons`. Recall and prepared context now expose corrections. |
| #164 · Manual read limits (#6073) | Callers can choose `limit` from 1 through 65,535 on paged reads that expose it. Omission keeps the tool's default. Automatic context and transport bounds remain separate. |
| #165 · Familiar context | `prepare_context` accepts `familiar` and `project`. Workers get whole lessons, with optional room notebooks for explicit handoffs. |
| #168 · Documentation | [Technical aliases](VOCABULARY.md), current [runtime contracts](ARCHITECTURE.md) and [verification commands](EVIDENCE.md). |

## Wave 2 — planned, not shipped

| Issue | Proposed work | Boundary today |
|---|---|---|
| #161 | Pulse v2: Atlas & Loom | The loopback console is live. The old public Pages pipeline is retired. |
| #166 | Kitten Rung 2: task-bounded ephemeral Orihon | Room capture does not archive subagent conversations. A notebook is not a transcript. |
| #167 | Kitten Rung 3: persistent familiar continuity and kitten-to-GIGA promotion | No independent familiar continuity or automatic promotion from worker activity. |

See [limitations](LIMITATIONS.md) for boundaries that do not imply a delivery commitment.
