# Spells gatekeeper, casts, tier chains, and evals

Status: `modeled` (2026-12-23; Bend2 reducer and formal laws proved in `laws/spell_gate/`, wrapped at the adapter edge, and mirrored in Hearth and SQL CHECKs).

## Clean-core M2

`crates/spells` resolves each spell and tier independently, room before House. A disabled room spell still wins. Every attempt, including a refusal over the bounce cap, returns `Error::SpellDisabled` without a receipt. Only explicit non-strict bindings for all roles let an unverifiable cast degrade; a missing binding keeps strict pinning on.

`record_cast` takes the terminal `SpellCastRecord` plus runner evidence. Hearth decides the phase from coverage, quotes, verifier samples, honesty and the effective bounce cap. A clean report needs a clean sample. Retry is not a terminal receipt. PostgreSQL checks the policy at insert and preserves the policy, evidence and decision, including the reason for refusal. Evaluations use the exact registry scope and Hearth's ratchet. Apply `crates/spells/sql/install.sql` after schema v1; v1 protects both ledgers against mutation and truncation.

Both current and baseline recall and false-positive rates must be within 0–10,000 basis points. `EvalScorecard` preserves these inputs and evidence. Installation leaves immutable v1 history untouched: rows without registry provenance remain in PostgreSQL but cannot count as scoped evaluations or verified cast receipts. New writes require provenance.

The `magic` wire family serves the registry, tier, cast and eval doors. A room reads its own scope or House scope and writes only its own; House writes need the Host's commons grant and are refused. House-scope cast history covers only rooms bound to the caller's operator.

The following census describes the legacy stack, not the M2 storage API.

## What it is

A spell is a portable multi-worker workflow declared in Git and registered in PostgreSQL.
Four linked machines govern spell execution and promotion: the registry enablement (`spells`), the tier-to-model binding (`spell_tier_chains`), the cast gatekeeper and receipt (`spell_casts`), and the longitudinal eval ratchet (`spell_eval_runs`).
A Bend2 reducer (`laws/spell_gate/spell_gate.bend`) owns the cast phase transitions, model honesty lattice, and four-way eval verdict.
TypeScript (`adapters/core/src/spell-gate.ts`) validates boundary values before calling the compiled Bend2 kernel (`laws/spell_gate/gate.mjs`).
Rust (`crates/hearth/src/spells.rs`, `crates/akasha/src/spells.rs`) and PostgreSQL (`substrate/migrations/0053_spells.sql`) enforce the same cast and eval invariants at persistence time.

## States

### SQL (`substrate/migrations/0053_spells.sql`)

- `spells` (`0053:110-130`): keyed by `(spell_id, scope)` (`0053:120`). `enabled BOOLEAN NOT NULL DEFAULT TRUE` (`0053:115`) switches a spell on or off for `"house"` or one room scope. `definition` must be a JSON object (`0053:129-130`).
- `spell_tier_chains` (`0053:140-154`): keyed by `(tier, scope)` (`0053:147`). `chain` is a non-empty JSON array of concrete model IDs (`0053:152-153`), and `strict_models BOOLEAN NOT NULL DEFAULT TRUE` (`0053:144`) gates unverifiable harnesses. Room scope overrides `"house"` scope.
- `spell_casts` (`0053:162-240`): keyed by `cast_id` (`0053:179`).
  - `outcome`: `delivered`, `degraded`, `retry`, `refused` (`0053:192-193`).
  - `model_honesty`: `primary`, `disclosed_fallback`, `unverifiable`, `silent_fallback` (`0053:194-195`).
  - `reason`: nullable text constrained by `outcome` (`0053:209-217`):
    - `delivered`: `reason IS NULL`.
    - `degraded`: any reason or NULL.
    - `retry`: `RetryCoverage`, `RetryQuotes`, or `RetryVerify`.
    - `refused`: `RSilentFallback`, `RUnverifiable`, `REmptyManifest`, or `RBounceLimit`.
  - Law CHECKs:
    - `spell_casts_counts_check` (`0053:196-203`): non-negative counts and `covered_count + not_covered_count <= manifest_count`.
    - `spell_casts_silent_fallback_law_check` (`0053:204-208`): `silent_fallback` requires `outcome = 'refused'` and `reason = 'RSilentFallback'`.
    - `spell_casts_delivered_law_check` (`0053:218-227`): `delivered` requires `manifest_count > 0`, `covered_count = manifest_count`, `not_covered_count = 0`, and `model_honesty = 'primary'`.
    - `spell_casts_degraded_law_check` (`0053:228-237`): `degraded` requires `manifest_count > 0`, `covered_count + not_covered_count = manifest_count`, `model_honesty <> 'silent_fallback'`, and either `not_covered_count > 0` or `model_honesty <> 'primary'`.
- `spell_eval_runs` (`0053:248-286`): keyed by `eval_id` (`0053:263`).
  - `verdict`: `allow`, `retry_eval`, `escalate`, `block` (`0053:272-273`).
  - `trials >= 0` (`0053:274-275`), `allow` requires `trials > 0` (`0053:276-277`), `recall_bp` in `0..=10000` (`0053:278-279`), `false_findings >= 0` (`0053:280-281`).
  - `spell_eval_runs_hard_checks_law_check` (`0053:282-283`): `(fidelity_ok AND coverage_ok AND fallback_ok) OR verdict = 'block'`.

### Formal Bend2 kernel (`laws/spell_gate/spell_gate.bend`, `laws/spell_gate/LAWS.bend`)

- `ModelHonesty` (`spell_gate.bend:6-10`): monotone lattice `Primary < DisclosedFallback < Unverifiable < SilentFallback`, joined by `merge_honesty` (`spell_gate.bend:147-162`).
- `Phase` (`spell_gate.bend:23-28`): `Running`, `Delivered`, `Degraded`, `Retry{reason}`, `Refused{reason}`. `phase_is_usable` (`spell_gate.bend:76-87`) returns `True` only for `Delivered` and `Degraded`.
- `VerifierSt` (`spell_gate.bend:30-33`): `VNotRun`, `VPassed{sampled, clean_sampled}`, `VFailed`.
- `CastSt` (`spell_gate.bend:35-49`): carries manifest counts, findings, `bad_quotes`, `honesty`, `strict_models`, `require_clean_sample`, `verifier`, `bounces`, `max_bounces`, and `phase`.
- `EvalVerdict` (`spell_gate.bend:58-62`): `Allow`, `RetryEval`, `Escalate`, `Block`, decided by `eval_decide` (`spell_gate.bend:298-320`).

### Adapter wrapper (`adapters/core/src/spell-gate.ts`)

Wraps `laws/spell_gate/gate.mjs` and validates every tag, boolean, recall basis point (`0..=10000`), and Bend2 immediate integer bound (`MAX_BEND_NAT = 2^48 - 1`, `spell-gate.ts:7-8`, `assertBendNat` `:205-221`, `assertNatSumInRange` `:232-239`) before invoking the kernel.

### Hearth and Akasha (`crates/hearth/src/spells.rs`, `crates/akasha/src/spells.rs`)

- `ModelHonesty` and `combine_honesty` (`hearth/spells.rs:212-270`), `CastOutcome` (`:273-303`), and `EvalVerdict` (`:306-336`) mirror the Bend2 and SQL vocabularies.
- `SpellDefinition::validate` (`hearth/spells.rs:370-446`) refuses raw provider/model IDs (`/` or `:`) in portable tiers (`validate_portable_tier`, `:55-65`).
- `TierChain::validate` (`hearth/spells.rs:460-491`) and `resolve_tier_chain` / `resolve_tier_chains` (`:494-543`) overlay room chains over `"house"` chains.
- `SpellCastInput::validate` (`hearth/spells.rs:569-677`) and `SpellEvalRunInput::validate` (`:697-734`) enforce the same formal laws before SQL writes.

## Transitions today

| Machine | Move | Writer |
|---|---|---|
| Cast gate | new cast → `Running`, `VNotRun`, `Primary` | `new_cast`, `spell_gate.bend:94-95`; `createCast`, `spell-gate.ts:442-455` |
| Cast gate | `EvWorker`: add `covered` or `not_covered`, join `honesty`, reset verifier → `VNotRun`, `Running` | `step_worker`, `spell_gate.bend:251-255`; `step`, `spell_gate.bend:259-260` |
| Cast gate | `EvResolveQuotes`: subtract fixed quotes and dropped findings, reset verifier → `VNotRun`, `Running` | `step`, `spell_gate.bend:261-262` |
| Cast gate | `EvVerifyPass`: verifier → `VPassed`, `Running` | `step`, `spell_gate.bend:263-264` |
| Cast gate | `EvVerifyFail`: verifier → `VFailed`, `bounces + 1`, `Running` | `step`, `spell_gate.bend:265-266` |
| Cast gate | `EvDeliver`: evaluate `honesty`, `strict_models`, `manifest`, `bounces`, coverage, quotes, verifier → `Delivered` / `Degraded` / `Retry` / `Refused` | `deliver_phase`, `spell_gate.bend:236-247`; `step`, `spell_gate.bend:267-268` |
| Eval gate | hard checks + trials + recall/FP comparison → `Allow` / `RetryEval` / `Escalate` / `Block` | `eval_decide`, `spell_gate.bend:298-320`; `decideEval`, `spell-gate.ts:499-520` |
| Registry (`spells`) | absent → active/disabled, or upsert `version`, `git_sha`, `enabled`, `definition` | `upsert_spell`, `akasha/spells.rs:335-366` |
| Tier chains | absent → bound, or upsert `chain`, `strict_models` | `upsert_tier_chain`, `akasha/spells.rs:391-418` |
| Cast receipts | insert immutable receipt row | `record_cast`, `akasha/spells.rs:446-484` |
| Eval scorecards | insert immutable eval run row | `record_eval_run`, `akasha/spells.rs:524-558` |

Callers: the native command router exposes `spell_list`, `spell_upsert`, `spell_tier_chains_resolve`, `spell_tier_chain_upsert`, `spell_cast_record`, `spell_casts_list`, `spell_eval_record`, and `spell_eval_latest` (`crates/akasha/src/native/mod.rs:343-366`, `mod.rs:1095-1219`).

## Rules

| # | Rule | Status | Evidence |
|---|---|---|---|
| L1 | `ModelHonesty` is monotone; `SilentFallback` never clears once observed. | holds (proved) | `merge_honesty` `spell_gate.bend:147-162`; `silent_fallback_is_sticky` `LAWS.bend:25-30`; `combine_honesty` `hearth/spells.rs:268-270`. |
| L2 | A cast tainted by `SilentFallback` always ends `Refused(RSilentFallback)`. | holds (proved) | `deliver_phase` `spell_gate.bend:238-239`; `silent_fallback_refuses` `LAWS.bend:33-35`; `hearth/spells.rs:623-629`, `:670-675`; CHECK `0053:204-208`. |
| L3 | Strict model pinning refuses `Unverifiable` with `RUnverifiable`. | holds (proved) | `deliver_phase` `spell_gate.bend:240-241`; `strict_unverifiable_refuses` `LAWS.bend:38-40`. |
| L4 | `Delivered` requires non-empty manifest, full coverage (`not_covered = 0`), zero bad quotes, passing verifier, and `Primary` honesty. | holds (proved) | `deliver_after_manifest`..`deliver_final` `spell_gate.bend:197-234`; `LAWS.bend:45-106`; `hearth/spells.rs:630-641`; CHECK `0053:218-227`. |
| L5 | `Degraded` requires full accounting (`covered + not_covered = manifest`), non-`SilentFallback` honesty, and either `not_covered > 0` or non-`Primary` honesty. | holds (proved) | `deliver_final` `spell_gate.bend:197-202`; `LAWS.bend:97-106`; `hearth/spells.rs:642-655`; CHECK `0053:228-237`. |
| L6 | Exceeding `max_bounces` refuses with `RBounceLimit`, and any `EvVerifyFail` clears prior verifier pass state. | holds (proved) | `step` `spell_gate.bend:265-266`; `deliver_after_bounces` `:222-227`; `LAWS.bend:79-87`. |
| L7 | Every `outcome` stores only its canonical `reason` set. | holds except unconstrained `degraded` | `hearth/spells.rs:657-669`; CHECK `0053:209-217`. See defect D2. |
| L8 | Any failed hard eval check (`fidelity_ok`, `coverage_ok`, `fallback_ok`) forces `verdict = 'block'`, and `allow` requires `trials > 0`. | holds (proved) | `eval_decide` `spell_gate.bend:298-320`; `LAWS.bend:111-205`; `hearth/spells.rs:719-728`; CHECKs `0053:276-277`, `:282-283`. |
| L9 | Room-scoped definitions and tier chains override `"house"` bindings without mutating `"house"`. | holds | `resolve_tier_chain` `hearth/spells.rs:494-520`; `list_effective_spells` `akasha/spells.rs:369-388`; `resolve_tier_chains` `:421-443`. |
| L10 | Cast receipts and eval scorecards are append-only. | holds in Rust; **broken in SQL** | `akasha/spells.rs` only inserts (`:446`, `:524`). SQL has no append-only trigger: see defect D1. |

## Defects

- **D1. `spell_casts` and `spell_eval_runs` lack SQL append-only triggers.**
  Migration `0053_spells.sql` adds `BEFORE UPDATE` `updated_at` triggers to `spells` (`0053:135-138`) and `spell_tier_chains` (`0053:159-161`), and adds no `BEFORE UPDATE OR DELETE` trigger to `spell_casts` or `spell_eval_runs`.
  Direct SQL can alter or delete recorded receipts and scorecards.
- **D2. `spell_casts.reason` is unconstrained for `degraded`, and cast/eval rows have no foreign key to `spells`.**
  `spell_casts_reason_law_check` (`0053:212`) and `SpellCastInput::validate` (`hearth/spells.rs:660`) accept any string or NULL for `degraded`.
  `spell_casts` and `spell_eval_runs` also store `spell_id` without a foreign key, so receipts can name unregistered spells.
- **D3. `spells` and `spell_tier_chains` upserts overwrite without optimistic concurrency or audit history.**
  `upsert_spell` (`akasha/spells.rs:346-353`) and `upsert_tier_chain` (`:401-406`) replace `enabled`, `version`, `definition`, and `chain` on conflict with no expected revision check.

## Target shape

1. **Formal kernel.** Keep `laws/spell_gate/spell_gate.bend` and `LAWS.bend` as the single transition owner for cast phases and eval verdicts, exercised through `adapters/core/src/spell-gate.ts`.
2. **SQL immutability.** Add `BEFORE UPDATE OR DELETE OR TRUNCATE` append-only triggers on `spell_casts` and `spell_eval_runs`. This fixes D1.
3. **Transition telemetry.** Record cast gate transitions in `insula.transitions` (`0045_insula_transitions.sql`) once the live cast runner invokes the gatekeeper end to end.

## Open rulings

- **R1. Degraded reason vocabulary (D2).** Proposal: define a closed reason vocabulary for `degraded` casts (such as `DegradedCoverage` and `DegradedFallback`) or keep `reason` NULL and derive causes from `not_covered_count` and `model_honesty`.
- **R2. Registry audit history (D3).** Proposal: keep `spells` and `spell_tier_chains` as mutable current bindings, and add an append-only change ledger only if multi-operator edits need conflict detection.
