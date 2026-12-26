# Docket

The Docket holds goals, their quests, and the attempts that rooms make on a quest.
Hearth owns the three machines in `crates/hearth/src/machines/docket.rs`.
`crates/docket/src/` applies them in PostgreSQL. The Docket needs a PostgreSQL House.

## Goal moves

| From | Event | To |
|---|---|---|
| `draft` | `activate` | `active` |
| `draft` | `archive` | `archived` |
| `active` | `complete` | `completed` |
| `active` | `archive` | `archived` |
| `completed` | `archive` | `archived` |

## Quest moves

| From | Event | To |
|---|---|---|
| `draft` | `offer` | `offered` |
| `draft` | `abandon` | `abandoned` |
| `offered` | `claim` | `claimed` |
| `offered` | `abandon` | `abandoned` |
| `claimed` | `yield_lease` | `offered` |
| `claimed` | `lease_expired` | `offered` |
| `claimed` | `submit` | `submitted` |
| `claimed` | `abandon` | `abandoned` |
| `submitted` | `settle_accepted` | `settled` |
| `submitted` | `reject_submission` | `refused` |
| `refused` | `reoffer` | `offered` |
| `refused` | `abandon` | `abandoned` |

A submitted quest cannot be abandoned. It must be reviewed first.

## Attempt moves

| From | Event | To |
|---|---|---|
| `active` | `yield_lease` | `yielded` |
| `active` | `reclaim` | `reclaimed` |
| `active` | `settle` | `settled` |

An item verdict is `met`, `rejected` or `not_applicable`. `pending` means that no verdict exists, and it cannot be submitted.

## Rules

- Every write needs an active spirit and the room's Docket capability. The Host holds the capability and the lease tokens. Neither appears in a reply.
- Only the goal owner can post, target, offer, reoffer or abandon a quest.
- Only an active goal accepts an offer, a reoffer or a new claim. Goal completion does not cancel a submission that awaits review.
- An offer needs at least one acceptance criterion. It freezes the target room, the title and the ordered criteria.
- A targeted quest can be claimed only by its target. The goal owner cannot be that target, so an independent reviewer exists.
- A quest has at most one active attempt. Each claim adds one to the claim epoch and mints one lease token.
- A lease lasts 15 minutes. Progress extends it. A new claim recovers an expired lease.
- Submission ends the lease and freezes the summary. The attempt stays `active` until review.
- The reviewer must name the current attempt and must not be its claimant. Each item takes one verdict.
- One `rejected` verdict refuses the quest at once. The quest settles when every item is `met` or `not_applicable`.
- A settled quest under an active recurrent goal creates one successor with the same criteria and offers it.
- An exact retry returns the first receipt, but never the lease token again. A changed request under the same retry key is refused.

## Reach

The Host exposes post, claim, progress, submit, item review and abandon, plus reads.
`post` creates a draft.
Goal changes, `target_draft`, `offer`, `reoffer`, `yield_lease` and `expire_lease` are methods of the `docket` crate without a Host command.
A room that the Host reopens is a new session. It cannot use a lease from the old one.

Tests: `crates/docket/tests/lifecycle.rs`, `crates/dispatch/tests/quests.rs`, `crates/dispatch/tests/planes.rs`.
