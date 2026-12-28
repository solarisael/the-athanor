# Roadmap

## Wave 1 — clean-core, targeting v0.8.0-rc.2

Implemented in source. This is not a release or deployment receipt.

| Change | Current contract |
|---|---|
| #162 · Commons corrections | `update_lesson` checks family, ID and current title. Commons lessons cannot be deleted through the room tool. The original operator can amend active commons memories at any scope (#176). Recall and prepared context now expose corrections. |
| #164 · Manual read limits (#6073) | Callers can choose `limit` from 1 through 65,535 on paged reads that expose it. Omission keeps the tool's default. Automatic context and transport bounds remain separate. |
| #165 · Familiar context | `prepare_context` accepts `familiar` and `project`. Workers get lessons for their task, with optional room notebooks for explicit handoffs. |
| #168 · Documentation | [Technical aliases](VOCABULARY.md), current [runtime contracts](ARCHITECTURE.md) and [verification commands](EVIDENCE.md). |

## Wave 2

Implemented in source. This is not a release or deployment receipt.

| Change | Current contract |
|---|---|
| #166 · Task archives | An OMP subagent folds its own long run after 20 tool turns, in a book separate from the room archive. PostgreSQL only. Expired books need a manual sweep. |
| #167 · Familiar continuity | A familiar with `persistent: true` keeps notes in its room and can propose up to three GIGA candidates per book. Nothing is promoted without a review. |
| #169 · Jev judge | Optional and off by default. Jev picks the `auto` mode, orders Recall and judges GIGA evidence, with local rules as the fallback. |

Planned, not shipped:

| Issue | Proposed work | Boundary today |
|---|---|---|
| #161 | Pulse v2: Atlas & Loom | The loopback console is live. The old public Pages pipeline is retired. |

See [limitations](LIMITATIONS.md) for boundaries that do not imply a delivery commitment.
