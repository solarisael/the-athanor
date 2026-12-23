# Spells — Reliability Contract and Architecture

Status: shipped runtime (`#44`). Verified against the code at commit `cf940f2`.
The core engine (`0053_spells.sql`, `laws/spell_gate/`, `spells/locust-swarm/`, `evals/spell-eval.ts`) is live with a 3-trial OMP baseline recorded at commit `9a5ece8`.
This document defines the contract that every House spell satisfies when it ships in The Athanor.

## 1. Purpose

A spell is a reusable House workflow. A spirit casts a spell, the spell runner dispatches workers through the active harness, deterministic code checks every mechanical proof, a verifier familiar checks a semantic sample, and the caster receives one compact, trustworthy report.

Shipping agent prompt files does not close a spell issue. A spell ships only when all four layers hold.

## 2. Authority Split — Git and PostgreSQL

Git and PostgreSQL work together by reference. Neither duplicates the other.

| Store | Owns | Examples |
|---|---|---|
| **Git** (the work) | Built-in spell definitions, formal laws and proofs, fixture packs, eval harnesses, diffs, and releases | `spells/<id>/spell.json`, `laws/spell_gate/{LAWS,spell_gate,PROOF}.bend`, `laws/spell_gate/gate.mjs`, `evals/spells/<id>/` |
| **PostgreSQL** (the House) | Live installation state, room and operator overrides, House model-chain bindings, cast logs, and longitudinal scorecards | `spells`, `spell_tier_chains`, `spell_casts`, `spell_eval_runs` (each linked by `git_sha` and `spell_version`) |

## 3. Two Spell Classes, One Universal Contract

Spells fall into two classes:

1. **Map-reduce scanners** (for example `locust-swarm`/`Enxame`, `gu-jar`, `gororoba`, `#46`): stateless workers inspect one target each and return structured findings.
2. **Stateful workflows** (for example `gu-walk`/`gu-shepherd`, `#45` Exorcism, `#47` Serpentine, `#48` Ariadne, `#49` Torch, `#77` The Pillars): a workflow prepares fixtures, servers, or branches, runs checks or edits, cleans up, and returns one structured report.

Every spell obeys the same universal invariants:

- A `run` receipt recording the harness, requested tier/chain, actual models, and four-state model honesty.
- Explicit `covered` and `notCovered` (with reasons) accounting for 100% of the target manifest. If every target is unreadable, `covered == 0` is intentionally `Degraded` when each omission has a nonempty reason, clean sampling is not required, and all other gates pass. This reports the omissions, not a clean scan.
- A `cleanup` receipt for stateful workflows.
- A `verifier` receipt recording sampled findings, sampled clean targets, failures, and bounce count.
- Typed `evidence[]` using one of five `ProofType` values (`adapters/core/src/spell-grader.ts`):
  - `file-quote`: verified mechanically against the target file on disk (with line relocation).
  - `command-repro`: currently validates JSON shape (`command`, integer `exitCode`, `outputExcerpt`) without re-executing the command (`mechanicallyVerified: false`).
  - `browser-walk`: verified against recorded browser-walk evidence.
  - `repo-diff`: verified against repository diff evidence.
  - `inferred`: explicit non-mechanical rationale; never counted as mechanically verified (`mechanicallyVerified: false`) and never scores as a true positive.

## 4. The Four Reliability Layers

### Layer 0 — Spell Record (Git + PostgreSQL)

- Built-in spells live in Git under `spells/<id>/spell.json` with `id`, `version`, `class`, `purpose`, `inputsSchema`, `roles` (declaring portable capability tiers), `reportSchema`, `proofCheckers`, and `evalSuite`.
- Schema migration `0053_spells.sql` creates the PostgreSQL House tables:
  - `spells`: live enabled/disabled registry and room/operator overrides seeded from Git definitions.
  - `spell_tier_chains`: House-owned mapping from portable capability tier to an ordered list of concrete harness model identifiers.
  - `spell_casts`: durable cast, bounce, coverage, and model-honesty receipts keyed by `spell_id`, `spell_version`, and `git_sha`.
  - `spell_eval_runs`: dated scorecard history keyed by `spell_id`, `spell_version`, and `git_sha`.

#### Live spell tools and Host scope rules

Eight spell tools are exposed on both OMP (`adapters/omp/house-proof/tools.ts`) and `athanor-house` MCP (`adapters/house-mcp/src/server.ts`).
The Host enforces explicit room-versus-house target scope (`crates/host/src/organ/mod.rs`, `crates/host/tests/spell_scope_integration.rs`):

| Tool | Host organ | Target scope policy |
|---|---|---|
| `spell_list` | `spell_list` | Room or `house` |
| `spell_upsert` | `spell_upsert` | Room or `house` |
| `spell_tier_chains` | `spell_tier_chains_resolve` | Room or `house` (room overrides `house`) |
| `spell_tier_chain_upsert` | `spell_tier_chain_upsert` | Room or `house` |
| `spell_cast_record` | `spell_cast_record` | Strictly room-scoped; Host refuses `house` target scope and binds the caller's room |
| `spell_casts` | `spell_casts_list` | Room (caller's room only) or `house` (lists casts across rooms) |
| `spell_eval_record` | `spell_eval_record` | Global eval history (room-independent) |
| `spell_eval_latest` | `spell_eval_latest` | Global latest eval (room-independent) |

### Layer 1 — Portable Capability Tiers and Loud Fallback

- Portable spells never hardcode operator provider accounts or model IDs. Each slot declares a capability tier (such as `swarm-cheap`, `verifier-sharp`, `shepherd-bash`).
- Each House binds tiers to its own ordered model chain in PostgreSQL. Harness adapters translate bindings to the active harness (`adapters/omp/house-proof/spell-agents.ts` in OMP; tier mapping in Antigravity).
- Every worker execution carries a four-state `ModelHonesty` classification (TypeScript PascalCase / Rust wire snake_case, `adapters/core/src/model-honesty.ts`, `crates/hearth/src/spells.rs`):
  1. `Primary` (`primary`): transcript or harness confirms the primary model ran with no fallback.
  2. `DisclosedFallback` (`disclosed_fallback`): an entry inside the recorded chain ran and the fallback is explicitly recorded.
  3. `Unverifiable` (`unverifiable`): the active harness does not expose per-worker model verification; refused when `strict_models = true`, downgraded to `Degraded` when `strict_models = false`.
  4. `SilentFallback` (`silent_fallback`): a worker ran outside the primary without disclosure (for example OMP `resolvedModelIsFallback: true` absent from the receipt). `SilentFallback` is sticky across the entire cast and always refuses delivery.

### Layer 2 — Two-Speed Eval Gate

Each spell carries a seeded fixture pack under `evals/spells/<id>/` containing:

- Positive cases: small self-contained fixtures with known planted defects drawn from real House incidents.
- Clean decoys: valid targets where `expectedFindings` is empty, catching over-eager spells.
- Fault cases: an excluded or unreadable target (must land in `notCovered`) and a forced fallback case.
- Optional `private: true` held-out House cases (same privacy contract as `adapters/omp/evals/recall-eval.ts`) to prevent prompt overfitting.

The gate runs at two speeds:

1. **Fast deterministic CI (every PR, zero LLM cost):** schema checks, PostgreSQL migration checks, Bend2 `--check-only` + `--verdict` + mutation proofs, host-edge validation, and mutation-tested grader checks over poisoned reports.
2. **Live model eval (`--mode live --harness omp|agy`):** compares trials against `baseline.json`. Only a harness executor can supply execution proof. `--receipts` replays findings for inspection; model claims, transcripts, and worker receipts in those files cannot establish `liveProven`.

Current harness status (`evals/spell-eval.ts`):

- `--mode live --harness omp` runs live headless OMP trials (`evals/omp-executor.ts`).
- `--mode live --harness agy` without `--receipts` is not yet wired; it exits with code `2` and reports `status: "harness-not-wired"`.

Recall is represented in integer basis points (`0..10000`) to avoid floating-point drift across platforms.

#### Four-Way Eval Verdict (`Allow` | `RetryEval` | `Escalate` | `Block`)

| Verdict | Condition | Meaning |
|---|---|---|
| **`Allow`** | Every cast is usable, all hard checks pass, `trials >= max(1, min_trials)`, recall `>=` baseline, and false findings `<=` baseline | Ship cleanly. |
| **`RetryEval`** | All hard checks pass and `trials < max(1, min_trials)` | Run remaining trials before ruling. |
| **`Escalate`** | All hard checks pass, `trials >= min_trials`, and results show a Pareto trade-off (one metric improved while the other worsened) | Present a ruling card to the operator to approve or reject a baseline update. |
| **`Block`** | Any hard deterministic check fails (immediate, never retried), or pure regression once `trials >= min_trials` | Block the change. |

### Layer 3 — Deterministic Control Plane and Verifier Gate

Deterministic code — never prose instructions inside the casting spirit's context — runs the spell loop:

1. Enumerate the target manifest and batch workers through the harness primitive (`task`/shepherd in OMP; `run_workflow` in Antigravity).
2. Verify **100%** of mechanical proofs deterministically (exact file quotes with line relocation, manifest coverage, and model-honesty transcripts).
3. Dispatch a verifier familiar (`Plumb`, `Fiel`, or `Prumo`) strictly for **semantic verification**: sampled findings for non-empty reports, plus 1 to 2 sampled "clean" targets when `require_clean_sample` is armed on empty reports.
4. Enforce a hard bounce cap (`max_bounces`, default `1`).

#### Four-Way Cast Outcome (`Delivered` | `Degraded` | `Retry` | `Refused`)

| Outcome | Condition | Meaning |
|---|---|---|
| **`Delivered`** | `manifest > 0`, `not_covered == 0`, `covered == manifest`, `bad_quotes == 0`, `model_honesty == Primary`, verifier passed | Spotless pass. Deliver compact report. |
| **`Degraded`** | `manifest > 0`, `covered + not_covered == manifest`, `bad_quotes == 0`, no `SilentFallback`, no strict `Unverifiable`, verifier passed, and (`not_covered > 0` or `DisclosedFallback` or non-strict `Unverifiable`) | Usable, visibly scarred pass. Keep verified work; forbid spotless label. |
| **`Retry`** (`RetryCoverage`, `RetryQuotes`, `RetryVerify`) | Recoverable gap while `bounces <= max_bounces` and no integrity breach | Runner re-runs missing slots, relocates or prunes bad quotes, or runs or re-runs verification. Never counts as delivered. |
| **`Refused`** (`RSilentFallback`, `RUnverifiable`, `REmptyManifest`, `RBounceLimit`) | Integrity breach, empty manifest, or `bounces > max_bounces` | Hard stop. Never delivered and never retried. |

## 5. Formal Gatekeeper (`laws/spell_gate/`)

Following Lessons `#494`, `#496`, and `#737`, the pure state transitions and verdict laws live in Bend2 (`laws/spell_gate/`):

- `LAWS.bend`: operator-owned human wall. Never weakened to ease a proof.
- `spell_gate.bend`: small pure reducer (`step`, `eval_decide`) with zero I/O.
- `PROOF.bend`: machine-checked proofs verified with pinned Bend2 `--check-only` (`ALL PROOFS CHECK`) and `--verdict` (independent kernel check), plus mutation checks proving every forbidden transition fails.
- `gate.mjs`: ES module emitted from `spell_gate.bend` and wrapped by a strict TypeScript host-edge validator (`adapters/core/src/spell-gate.ts`) so both Linux and Windows run the verified gate with zero Bend2 runtime dependency.

## 6. Shipped Foundation and Next Spells

The four foundation layers and first proved spell are shipped:

1. **Gatekeeper (shipped):** `laws/spell_gate/{LAWS,spell_gate,PROOF}.bend`, emitted `laws/spell_gate/gate.mjs`, and host-edge wrapper `adapters/core/src/spell-gate.ts`.
2. **Layer 0 and Layer 1 (shipped):** `substrate/migrations/0053_spells.sql`, `crates/hearth/src/spells.rs`, `crates/akasha/src/spells.rs`, and `adapters/core/src/model-honesty.ts`. Host organ routing exposes all eight live spell tools on OMP and `athanor-house` MCP.
3. **Layer 2 and Layer 3 (shipped for OMP):** `adapters/core/src/spell-grader.ts`, `evals/spell-eval.ts`, and `evals/omp-executor.ts`. Live Antigravity execution (`--harness agy` without `--receipts`) and live `command-repro` execution remain open follow-ups.
4. **First proved spell (shipped):** `spells/locust-swarm/spell.json` (`Enxame`) and its 10-case fixture pack (`evals/spells/locust-swarm/cases.json`). Its live 3-trial OMP baseline is recorded at `9a5ece8` (`minRecallBp: 8333`, `maxFalseFindings: 0`, `liveProven: true`).
5. **Next spells (remaining):** `gu-walk`, `gu-jar`, `gororoba`, `#45`–`#55`, and `#77` plug into the same engine one at a time.
