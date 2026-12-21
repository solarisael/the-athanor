# Spells — Reliability Contract and Architecture

Status: Specification (`#44`, agreed 2026-12-21).
This document defines the contract that every House spell must satisfy before
it ships in The Athanor.

## 1. Purpose

A spell is a reusable House workflow. A spirit casts a spell, the spell runner
dispatches workers through the active harness, deterministic code checks every
mechanical proof, a verifier familiar checks a semantic sample, and the caster
receives one compact, trustworthy report.

Shipping agent prompt files does not close a spell issue. A spell ships only
when all four layers hold.

## 2. Authority Split — Git and PostgreSQL

Git and PostgreSQL work together by reference. Neither duplicates the other.

| Store | Owns | Examples |
|---|---|---|
| **Git** (the work) | Built-in spell definitions, formal laws and proofs, fixture packs, eval harnesses, diffs, and releases | `spells/<id>/spell.json`, `laws/spell_gate/{LAWS,spell_gate,PROOF}.bend`, `laws/spell_gate/gate.mjs`, `evals/spells/<id>/` |
| **PostgreSQL** (the House) | Live installation state, room and operator overrides, House model-chain bindings, cast logs, and longitudinal scorecards | `spells`, `spell_tier_chains`, `spell_casts`, `spell_eval_runs` (each linked by `git_sha` and `spell_version`) |

## 3. Two Spell Classes, One Universal Contract

Spells fall into two classes:

1. **Map-reduce scanners** (for example `locust-swarm`/`Enxame`, `gu-jar`,
   `gororoba`, `#46`): stateless workers inspect one target each and return
   structured findings.
2. **Stateful workflows** (for example `gu-walk`/`gu-shepherd`, `#45` Exorcism,
   `#47` Serpentine, `#48` Ariadne, `#49` Torch, `#77` The Pillars): a workflow
   prepares fixtures, servers, or branches, runs checks or edits, cleans up,
   and returns one structured report.

Every spell obeys the same universal invariants:
- A `run` receipt recording the harness, requested tier/chain, actual models,
  and four-state model honesty.
- Explicit `covered` and `notCovered` (with reasons) accounting for 100% of the
  target manifest. If every target is unreadable, `covered == 0` is intentionally
  `Degraded` when each omission has a nonempty reason, clean sampling is not
  required, and all other gates pass. This reports the omissions, not a clean scan.
- A `cleanup` receipt for stateful workflows.
- A `verifier` receipt recording sampled findings, sampled clean targets,
  failures, and bounce count.
- Typed `evidence[]` validated by class-specific deterministic proof checkers:
  `file-quote`, `command-repro`, `browser-walk`, or `repo-diff`.

## 4. The Four Reliability Layers

### Layer 0 — Spell Record (Git + PostgreSQL)

- Built-in spells live in Git under `spells/<id>/spell.json` with `id`,
  `version`, `class`, `purpose`, `inputsSchema`, `roles` (declaring portable
  capability tiers), `reportSchema`, `proofCheckers`, and `evalSuite`.
- Schema migration `0053_spells.sql` creates the PostgreSQL House tables:
  - `spells`: live enabled/disabled registry and room/operator overrides seeded
    from Git definitions.
  - `spell_tier_chains`: House-owned mapping from portable capability tier to
    an ordered list of concrete harness model identifiers.
  - `spell_casts`: durable cast, bounce, coverage, and model-honesty receipts
    keyed by `spell_id`, `spell_version`, and `git_sha`.
  - `spell_eval_runs`: dated scorecard history keyed by `spell_id`,
    `spell_version`, and `git_sha`.

### Layer 1 — Portable Capability Tiers and Loud Fallback

- Portable spells never hardcode operator provider accounts or model IDs. Each
  slot declares a capability tier (such as `swarm-cheap`, `verifier-sharp`,
  `shepherd-bash`).
- Each House binds tiers to its own ordered model chain in PostgreSQL. Harness
  adapters translate bindings to the active harness (generated agent files in
  OMP; tier mapping in Antigravity).
- Every worker execution carries a four-state honesty classification:
  1. `Primary` (`verified-primary`): transcript or harness confirms the primary
     model ran with no fallback.
  2. `DisclosedFallback` (`disclosed-fallback`): an entry inside the recorded
     chain ran and the fallback is explicitly recorded.
  3. `Unverifiable` (`harness-unverifiable`): the active harness does not
     expose per-worker model verification; refused when `strict_models = true`,
     downgraded to `Degraded` when `strict_models = false`.
  4. `SilentFallback`: a worker ran outside the primary without disclosure (for
     example OMP `resolvedModelIsFallback: true` absent from the receipt).
     `SilentFallback` is sticky across the entire cast and always refuses
     delivery.

### Layer 2 — Two-Speed Eval Gate

Each spell carries a seeded fixture pack under `evals/spells/<id>/` containing:
- Positive cases: small self-contained fixtures with known planted defects
  drawn from real House incidents.
- Clean decoys: valid targets where `expectedFindings` is empty, catching
  over-eager spells.
- Fault cases: an excluded/unreadable target (must land in `notCovered`) and a
  forced fallback case.
- Optional `private: true` held-out House cases (same privacy contract as
  `adapters/omp/evals/recall-eval.ts`) to prevent prompt overfitting.

The gate runs at two speeds:
1. **Fast deterministic CI (every PR, zero LLM cost):** schema checks,
   PostgreSQL migration checks, Bend2 `--check-only` + `--verdict` + mutation
   proofs, host-edge validation, and mutation-tested grader checks over
   poisoned reports.
2. **Live model eval (`--mode live --harness omp|agy`):** compares trials
   against `baseline.json`. Only a harness executor can supply execution proof.
   `--receipts` replays findings for inspection; model claims, transcripts and
   worker receipts in those files cannot establish `liveProven`.

Recall is represented in integer basis points (`0..10000`) to avoid floating
point drift across platforms.

#### Four-Way Eval Verdict (`Allow` | `RetryEval` | `Escalate` | `Block`)

| Verdict | Condition | Meaning |
|---|---|---|
| **`Allow`** | Every cast is usable, all hard checks pass, `trials >= max(1, min_trials)`, recall `>=` baseline, and false findings `<=` baseline | Ship cleanly. |
| **`RetryEval`** | All hard checks pass and `trials < max(1, min_trials)` | Run remaining trials before ruling. |
| **`Escalate`** | All hard checks pass, `trials >= min_trials`, and results show a Pareto trade-off (one metric improved while the other worsened) | Present a ruling card to the operator to approve or reject a baseline update. |
| **`Block`** | Any hard deterministic check fails (immediate, never retried), or pure regression once `trials >= min_trials` | Block the change. |

### Layer 3 — Deterministic Control Plane and Verifier Gate

Deterministic code — never prose instructions inside the casting spirit's
context — runs the spell loop:
1. Enumerate the target manifest and batch workers through the harness
   primitive (`task`/shepherd in OMP; `run_workflow` in Antigravity).
2. Verify **100%** of mechanical proofs deterministically (exact file quotes
   with line relocation, command outputs, transcript lines, manifest coverage,
   and model-honesty transcripts).
3. Dispatch a verifier familiar (`Plumb`, `Fiel`, or `Prumo`) strictly for
   **semantic verification**: sampled findings for non-empty reports, plus 1–2
   sampled "clean" targets when `require_clean_sample` is armed on empty
   reports.
4. Enforce a hard bounce cap (`max_bounces`, default `1`).

#### Four-Way Cast Outcome (`Delivered` | `Degraded` | `Retry` | `Refused`)

| Outcome | Condition | Meaning |
|---|---|---|
| **`Delivered`** | `manifest > 0`, `not_covered == 0`, `covered == manifest`, `bad_quotes == 0`, `model_honesty == Primary`, verifier passed | Spotless pass. Deliver compact report. |
| **`Degraded`** | `manifest > 0`, `covered + not_covered == manifest`, `bad_quotes == 0`, no `SilentFallback`, no strict `Unverifiable`, verifier passed, and (`not_covered > 0` or `DisclosedFallback` or non-strict `Unverifiable`) | Usable, visibly scarred pass. Keep verified work; forbid spotless label. |
| **`Retry`** (`RetryCoverage`, `RetryQuotes`, `RetryVerify`) | Recoverable gap while `bounces <= max_bounces` and no integrity breach | Runner re-runs missing slots, relocates/prunes bad quotes, or runs/re-runs verification. Never counts as delivered. |
| **`Refused`** (`RSilentFallback`, `RUnverifiable`, `REmptyManifest`, `RBounceLimit`) | Integrity breach, empty manifest, or `bounces > max_bounces` | Hard stop. Never delivered and never retried. |

## 5. Formal Gatekeeper (`laws/spell_gate/`)

Following Lessons `#494`, `#496`, and `#737`, the pure state transitions and
verdict laws live in Bend2 (`laws/spell_gate/`):
- `LAWS.bend`: operator-owned human wall. Never weakened to ease a proof.
- `spell_gate.bend`: small pure reducer (`step`, `eval_decide`) with zero I/O.
- `PROOF.bend`: machine-checked proofs verified with pinned Bend2
  `--check-only` (`ALL PROOFS CHECK`) and `--verdict` (independent kernel
  check), plus mutation checks proving every forbidden transition fails.
- `gate.mjs`: ES module emitted from `spell_gate.bend` and wrapped by a strict
  TypeScript host-edge validator (`adapters/core/src/spell-gate.ts`) so both
  Linux and Windows run the verified gate with zero Bend2 runtime dependency.

## 6. Build Order

1. **Gatekeeper (`laws/spell_gate/` + `adapters/core/src/spell-gate.ts`):**
   seal `LAWS.bend`, prove `PROOF.bend` + mutation kills, emit `gate.mjs`, wire
   pinned Bend2 CI check.
2. **Layer 0 + Layer 1 (`0053_spells.sql`, `crates/hearth`, `crates/host`,
   `adapters/core/src/model-honesty.ts`):** PostgreSQL tables, Host organs,
   tier→chain bindings, and transcript honesty verification.
3. **Layer 2 + Layer 3 (`adapters/core/src/spell-grader.ts`,
   `evals/spell-eval.ts`):** deterministic proof/coverage/fallback grader,
   mutation tests, and eval harness.
4. **First proved spell (`locust-swarm` / `Enxame`):** canonical Git spec,
   seeded 10-case fixture pack (positives, clean decoys, fault cases), live
   eval baseline, then ship.
5. Remaining spells (`gu-walk`, `gu-jar`, `gororoba`, `#45`–`#55`, `#77`) plug
   into the same engine one at a time.
