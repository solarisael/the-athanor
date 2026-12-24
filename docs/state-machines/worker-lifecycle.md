# Worker lifecycle

Status: `census` (2026-11-06).

## What it is

A worker is one bounded task child that a parent session spawns.
One native task call owns a swarm. Each task slot owns one book.
Each book holds one or more instances, and each successor instance links to its predecessor.
An instance moves through `working`, `wrapping`, `handoff_only`, and `retired` as its context fills.
The rules live in one engine, `hearth::worker_lifecycle`.
Two stores persist the engine output: PostgreSQL (AKASHA) and the Host Vault journal.
The OMP adapter keeps a local copy of the state in each parent session and in each worker session.

## States

### SQL (`substrate/migrations/0034_worker_lifecycle.sql`, `0052_worker_lifecycle_admission.sql`)

- `instances.state`: `working`, `wrapping`, `handoff_only`, `retired` (`0034:168-169`).
- `instances.settled_outcome`: NULL, `completed`, `failed`, `aborted` (`0034:174`).
- Instance side fields: `warned` (`0034:170`), `handoff_requests` 0 to 2 (`0034:171`), `checkpoint_sequence` (`0034:172`), `handoff` (`0034:173`), `bound_session` (`0034:165`).
- `worker_lifecycle.instance_admissions` (`0052:50-54`): companion relation keyed by `instance_id` (`ON DELETE CASCADE`) storing verified project admission `JSONB NOT NULL`, separate from `instances` so `0034`'s column contract stays intact. An absent row marks an unverified reservation refused by the staged worker gate at open (`0052:3-6`).
- One combination CHECK: a retired instance has a handoff (`0034:182-183`).
- `swarms.disposed_at`: NULL is live, set is disposed (`0034:138`).
- `entries` is append-only until the swarm is disposed (trigger `0034:214-231`).
- `retained` and `dispositions` are append-only (triggers `0034:259-275`).

### Engine (`crates/hearth/src/worker_lifecycle/`)

- `InstanceState` (`model.rs:9-14`) derives `Ord` (`model.rs:7`). The order is the transition order.
- `settled_outcome` is `Option<String>` (`model.rs:115`). The typed `SettleOutcome` exists only in the request (`request.rs:129-134`).
- `InstanceRecord.admission` (`model.rs:120`): `Option<WorkerAdmission>`, preserved on prepare, returned on open (`engine.rs:873`), and checked in `prepare_successor` (`engine.rs:676-689`).
- `Settle.before_first_request` (`request.rs:157`): `Option<bool>`; when true on `Failed` or `Aborted` with zero own entries, no checkpoint, zero handoff requests, and no unresolved operations, `settle_instance` synthesizes a complete `EntryAuthor::Lifecycle` handoff so a successor can start without manual repair (`engine.rs:1235-1273`).
- `SwarmRecord.disposed_ms` (`model.rs:47`) is the disposal latch.
- `InstanceRecord::inactive` (`model.rs:131-133`): `Retired`, or any `settled_outcome`.
- Thresholds: warn at 40 %, handoff-only at 60 %, 2 handoff requests (`mod.rs:39-43`).
- `apply` (`engine.rs:422-508`) is the one entry. It takes the call, the swarm aggregate, the time, and an id source. It returns a `Step` with effects.

### Stores

- AKASHA: `worker_lifecycle` (`crates/akasha/src/worker_lifecycle/mod.rs:43-110`) locks the swarm, replays a committed request, calls `apply`, and persists `instances` (`mod.rs:453`) and `instance_admissions` (`mod.rs:478-483`).
- Vault: the Host journal (`crates/host/src/organ/worker_lifecycle.rs:1-13`) does the same steps over an append-only JSONL file, including `admission`.

### Adapter (`adapters/omp/house-proof/worker-lifecycle.ts`)

- `WorkerState` (`worker-lifecycle.ts:101-119`) holds `state` (`LifecycleState`, `:76`), a separate `retired` flag, `handoffComplete`, optional `admission` (`:107`), and the counters `handoffRequests`, `remainingRequests`, `checkpointFailures`, `notebookGaps`.
- `Reservation` (`:83-99`) holds verified `admission` (`:91`) and two independent flags, `consumed` and `released`.
- `SlotRecord` (`:140-152`) holds three independent flags: `started`, `settled`, and `requestSent` (`:147`).
- `SessionState` (`:121-131`) holds `projectPacket` (`:128`, kept outside transcript compaction) and `packetDelivered` (`:129`, reset on `context` and `before_provider_request`, set true only after `requireProviderPacket` succeeds, and enforced by `workerToolGate`).

The effective reservation states are `Pending`, `Reserved`, `Consumed`, and `Released`.
The effective slot states are `Unstarted`, `Started`, and `Settled`.
No field names these states.

## Transitions today

| Layer | Move | Writer |
|---|---|---|
| Engine | → `working` (new swarm, book, instance, optional `admission`) | `prepare_new`, `engine.rs:569`; `new_instance`, `engine.rs:520-550` |
| Engine | → `working` (successor, enforcing matching `admission` target scope) | `prepare_successor`, `engine.rs:637-730` (scope check `engine.rs:676-689`) |
| Engine | bind session, clear `settled_outcome`, return `admission` | `open_reservation`, `engine.rs:732-880` (`admission` at `engine.rs:873`) |
| Engine | `working` → `wrapping` → `handoff_only` (usage) | `observe_usage`, `engine.rs:1049`; `warned` at `engine.rs:1052` |
| Engine | `handoff_only`: count one request | `engine.rs:1055-1058` |
| Engine | `handoff_only`: budget spent, signal only | `retire_required`, `engine.rs:1059`, `engine.rs:1084` |
| Engine | any → `retired` (terminal checkpoint, or checkpoint in `handoff_only`) | `checkpoint_report` → `retire`, `engine.rs:1154-1189` |
| Engine | checkpoint, no state change | `engine.rs:1185` |
| Engine | any → `retired` + `settled_outcome` failed or aborted (synthesizes `Lifecycle` handoff when `before_first_request` holds) | `settle_instance`, `engine.rs:1230-1273` |
| Engine | set `settled_outcome = completed`, state unchanged | `engine.rs:1275-1293` |
| Engine | repair an incomplete handoff | `repair_handoff`, `engine.rs:1348-1404` |
| Engine | swarm live → disposed, books cleared | `dispose_swarm`, `engine.rs:1407-1470` |
| AKASHA | instance full-image upsert and `instance_admissions` insert | `akasha/.../mod.rs:453`, `mod.rs:478-483` |
| AKASHA | swarm `disposed_at` | `mod.rs:367` |
| AKASHA | disposition row, then cascade delete (including `instance_admissions`) | `mod.rs:377`, `mod.rs:391-396` |
| Vault | journal line, full book image | `append`, `worker_lifecycle.rs:522-536`; replay `absorb`, `worker_lifecycle.rs:277` |
| Adapter | reservation → `Pending` | `worker-lifecycle.ts:870` |
| Adapter | `Pending` → `Reserved` | `worker-lifecycle.ts:849-850` |
| Adapter | `Reserved` → `Released` | `worker-lifecycle.ts:960` |
| Adapter | `Reserved` → `Consumed` | `worker-lifecycle.ts:984-985` |
| Adapter | slot `Unstarted` → `Started` | `linkSlot`, `worker-lifecycle.ts:460-465` |
| Adapter | slot `requestSent` → true | `worker-lifecycle.ts:1075`, `worker-lifecycle.ts:1445` |
| Adapter | slot → `Settled` (passes `beforeFirstRequest: true` when `!requestSent`) | `settleSlot`, `worker-lifecycle.ts:1015-1030` |
| Adapter | slot `Unstarted` → `Settled` (never started) | `cancelUnstartedSlots`, `worker-lifecycle.ts:1106-1130` |
| Adapter | worker state + `admission` + `projectPacket` from open | `worker-lifecycle.ts:1173-1222`, persist `:1217-1222` |
| Adapter | `context` / `before_provider_request` enforce `admission` + `projectPacket` and latch `packetDelivered` | `worker-lifecycle.ts:1384-1446` |
| Adapter | `workerToolGate` blocks tools without verified `admission` or delivered `projectPacket` | `worker-lifecycle.ts:1468-1476` |
| Adapter | worker state from observe | `applyObservation`, `worker-lifecycle.ts:1277-1284`, persist `:1283` |
| Adapter | worker state from checkpoint | `worker-lifecycle.ts:1538-1539` |
| Adapter | worker → `retired` | `markRetired`, `worker-lifecycle.ts:794-805` |
| Adapter | replay from the session file | `restore`, `worker-lifecycle.ts:469-560` |

The cross-layer links:

- Every adapter write goes to the Host as a `worker_lifecycle` call, which runs `apply` once.
- The engine answers `retireRequired`. The adapter then sends `settle failed` (`worker-lifecycle.ts:1358-1363`, `:815-827`).
- The parent settles each slot with the native task status when the child ends, sending `beforeFirstRequest: true` when no provider request started (`worker-lifecycle.ts:1015-1025`).
- In the House task adapter, project-stage admission precedes `Pending`: an invalid scope or failed required stage page blocks all slots before reservation. `worker_notebook successor` inherits the predecessor's scope and checks it before preparing the next instance (`worker-lifecycle.ts:1750-1762`). A staged worker verifies its reserved artifact on open (`worker-lifecycle.ts:1173-1213`) and cannot call tools until `before_provider_request` delivers `projectPacket` and sets `packetDelivered = true` (`worker-lifecycle.ts:1423-1476`). See [worker stage admission](../LESSONS.md#worker-stage-admission).
- Orihon reads liveness from the store: SQL text at `crates/host/src/organ/orihon/mod.rs:514`, or the Vault journal at `worker_lifecycle.rs:417`.

## Rules

| # | Rule | Status | Evidence |
|---|---|---|---|
| L1 | An instance state only moves right. | holds in the engine | `max` at `engine.rs:1049`; only `retire` writes `Retired` (`engine.rs:1123`). The stores do not enforce it: see D1. |
| L2 | A retired instance has a handoff record. | holds | CHECK `0034:182-183`; `engine.rs:1114-1123` |
| L3 | A retired instance cannot open, read, append, observe, or checkpoint. | holds | `engine.rs:750`, `:890`, `:918`, `:1026`, `:1162` |
| L4 | A successor needs the last instance, retired, with a usable handoff and matching admission target scope. | holds | `engine.rs:656-689` |
| L5 | `handoff_requests` stays in 0 to 2 and grows only in `handoff_only`. | holds | `engine.rs:1055-1060`; CHECK `0034:171` |
| L6 | An instance with a spent budget retires. | **broken when the settle call fails** | See defect D2. |
| L7 | `failed` and `aborted` settlement retire the instance. | holds in the engine | `engine.rs:1230-1273`. SQL does not check it: see D3. |
| L8 | Disposal runs once, over inactive instances only. | holds | `engine.rs:1417-1430` |
| L9 | Entries change only by whole-swarm disposal. | holds | trigger `0034:214-231`; `disposed_at` is written at `mod.rs:367` before the deletes at `mod.rs:391-396` |
| L10 | All liveness checks agree. | holds today | `model.rs:131-133`, `orihon/mod.rs:514`, `worker_lifecycle.rs:417`. Three copies: see D5. |
| L11 | The adapter state matches the Host state. | **broken** | See defects D2 and D7. |
| L12 | Each slot settles once. | holds | guard `worker-lifecycle.ts:1017`, filter `:1114` |
| L13 | A reservation is consumed or released, never both. | holds in the writers | Release needs a marker plan (`worker-lifecycle.ts:953`). Consume needs a plan without a marker (`:983`). The type permits both: see D8. |
| L14 | A staged worker does not run tools without verified `admission` and delivered `projectPacket`. | holds | `context` `:1384-1407`, `before_provider_request` `:1423-1446`, `workerToolGate` `:1468-1476`. |

## Defects

- **D1. The stores do not enforce monotonic order.**
  The AKASHA upsert writes `state=EXCLUDED.state` with no condition (`akasha/.../mod.rs:453`).
  The SQL CHECK lists the values only (`0034:168-169`).
  The Vault journal replays full book images with no order check (`worker_lifecycle.rs:299-305`).
  The engine is the only writer today, so the order holds.
- **D2. A spent handoff budget depends on the adapter to retire.**
  The engine sets `retire_required` and keeps `handoff_only` (`engine.rs:1055-1060`).
  The adapter then sends `settle failed` (`worker-lifecycle.ts:1358-1363`).
  If that call fails, the adapter retires locally and the Host keeps `handoff_only` (`worker-lifecycle.ts:824-826`).
  No Host timer retires the instance.
  The next fix is the parent settlement when the native task ends (`worker-lifecycle.ts:1015-1025`).
- **D3. SQL permits contradictory combinations.**
  `settled_outcome` `failed` or `aborted` with a state other than `retired` is legal (`0034:174`).
  `handoff` with a state other than `retired` is legal. Only the converse has a CHECK (`0034:182-183`).
  `warned = false` with state `wrapping` or later is legal (`0034:170`). The engine sets both in one step (`engine.rs:1049-1053`).
  `handoff_requests > 0` with a state other than `handoff_only` is legal (`0034:171`).
  The writers keep them consistent today.
- **D4. `settled_outcome` has no Rust type.**
  The model stores `Option<String>` (`model.rs:115`). AKASHA reads the raw text (`akasha/.../mod.rs:260`).
  The SQL CHECK stops an unknown value in PostgreSQL (`0034:174`).
  The Vault journal deserializes the same `Option<String>`, so it accepts any text (`worker_lifecycle.rs:38-52`).
- **D5. The liveness predicate exists three times.**
  `InstanceRecord::inactive` (`model.rs:131-133`) is the engine copy.
  The Orihon PostgreSQL path restates it in SQL text and adds `disposed_at` (`orihon/mod.rs:514`).
  The Orihon Vault path calls `inactive()` and adds `disposed_ms` (`worker_lifecycle.rs:417`).
  The three agree today. A change to one copy does not change the others.
- **D6. `swarms.disposed_at` has no guard.**
  The `swarms` table has no trigger (`0034:130-143`).
  An UPDATE can clear `disposed_at` after the entries are deleted.
  An UPDATE can set `disposed_at` with no `dispositions` row.
  `swarms.disposed_at` and `dispositions.disposed_at` hold the same value twice (`0034:138`, `0034:256`).
  The engine writes both from one `now_ms` (`engine.rs:1460-1463`).
- **D7. The adapter replay is weaker than the live path.**
  Replay changes an unknown `bound` state to `working` (`worker-lifecycle.ts:539`). The live path throws on an unknown state (`:309-315`).
  Replay accepts a `state` line in any order (`:544`). A `state` line after a `retired` line gives `retired === true` with a state other than `retired`.
  `state` and `retired` hold the same fact twice (`:108-109`).
  `markRetired` on an open that answers `retired` (`:1232`) does not run: the engine refuses that open (`engine.rs:750`). This is an inference from the code; no test confirms it (`unverified`).
- **D8. The adapter flags permit contradictory combinations.**
  `consumed` and `released` are independent (`worker-lifecycle.ts:94-95`).
  `linkSlot` sets `started` with no `settled` check (`:462`), so a settled slot can become started.
  The writers keep them consistent today.
- **D9. The predecessor link has no foreign key.**
  `predecessor_instance_id` has no REFERENCES clause (`0034:161`).
  The engine sets it only from a found instance (`engine.rs:651-655`, `:701`).

## Target shape

1. **Bend2 model.** Model the instance, the swarm, the reservation, the slot, and the adapter copy. Prove L1 to L13.
   The proof must fail on L6 and L11 against today's transitions; this shows that it catches real defects.
2. **Engine.** Keep `apply` as the single transition owner. It is already one step function over one aggregate.
   Retire the instance inside `observe_usage` when the budget is spent. This fixes D2 and L6.
   Replace `settled_outcome: Option<String>` with `Option<SettleOutcome>`. This fixes D4.
   Move the liveness predicate to one function that also takes the swarm. Both Orihon paths call it. This fixes D5.
3. **SQL.** Add guards in a new migration, and keep the engine as the owner.
   Add CHECKs for the D3 combinations.
   Add a BEFORE UPDATE trigger on `instances` that refuses a state decrease. This fixes D1 for PostgreSQL.
   Add a BEFORE UPDATE trigger on `swarms` that refuses a change to a set `disposed_at`. This fixes D6.
4. **Vault journal.** On replay, refuse a book image that moves a state left. This fixes D1 for the Vault store.
5. **Adapter.** Replace `state` and `retired` with one tagged state. Replay goes through the same parse and order check as the live path. This fixes D7.
   Replace `consumed` and `released` with one reservation status. Replace `started` and `settled` with one slot status. This fixes D8.
6. **Contract test.** CI runs the same random event sequences through the Bend2 model and through `apply`, and compares the states.

## Open rulings

- **R1. Who retires a spent budget.** Proposal: the engine retires the instance in `observe_usage` with `complete=false` and outcome `failed`, in the same commit. The adapter then only reads the answer. This removes the dependence on a second call.
- **R2. Does `completed` retire.** Proposal: keep today's behavior. `completed` marks the instance inactive and a reopen clears it (`engine.rs:800`, `model.rs:113`). A successor still needs `failed`, `aborted`, or a terminal checkpoint. Record this rule in the module docs.
- **R3. SQL guards.** Proposal: add the CHECKs and the two triggers from Target shape item 3. The engine stays the owner; the guards only refuse a move that the engine never makes.
- **R4. D9: fix or accept.** Proposal: add a self-referencing foreign key on `predecessor_instance_id` with the default `NO ACTION`. Disposal deletes all instances of a swarm in one statement (`akasha/.../mod.rs:388`). PostgreSQL checks a `NO ACTION` key at the end of that statement, so the delete stays legal.
