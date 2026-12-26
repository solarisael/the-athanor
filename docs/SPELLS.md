# Spells

A spell is a reusable House workflow for several workers.
A spirit casts it, workers inspect or change their targets, code checks the mechanical proof, a verifier checks a sample, and the caster receives one compact report.

This document covers what the House stores and enforces, and what a spell must do to earn a clean result.
[The state machine contract](./state-machines/spells.md) owns the transitions.

## What ships

| Part | State |
|---|---|
| Registry, tier bindings, cast receipts, eval ledger | Built, in PostgreSQL ([`crates/spells/`](../crates/spells/)) |
| Cast and eval decisions | Built, in Rust ([`crates/hearth/src/machines/spells.rs`](../crates/hearth/src/machines/spells.rs)) |
| Formal model of those decisions | Built and checked in CI ([`laws/spell_gate/`](../laws/spell_gate/)) |
| First spell definition and its prompts | Built ([`spells/locust-swarm/`](../spells/locust-swarm/)) |
| Automatic cast runner | Not in this repository |
| Eval runner and fixture packs | Not in this repository |

The House does not dispatch the workers, open the target files, or check a quote.
The caster does that work through its harness and submits the counts.
The House then decides whether those counts support the claimed result.
**A stored receipt proves that the counts satisfy the rules. It does not prove that the counts are true.**

Spells need PostgreSQL. Vault mode refuses the spell tools.

## Who owns what

- **Git** owns the definitions in this repository, their prompts, and the formal laws.
- **PostgreSQL** owns what a House has registered: definitions, enabled state, model bindings, receipts, and evals.

A definition in Git is not active until it is registered. Nothing registers it automatically.

## A spell definition

[`spells/locust-swarm/spell.json`](../spells/locust-swarm/spell.json) is the working example: one read-only scout per file, one question, and an independent verifier.

| Field | Meaning |
|---|---|
| `id`, `aliases` | Kebab-case names |
| `version` | A positive integer or SemVer |
| `class` | `map-reduce` for one worker per target, or `stateful-workflow` for a workflow that prepares, acts, and cleans up |
| `purpose` | What the spell does |
| `roles` | At least one role. Each has a capability `tier`, its `tools`, and a relative `promptFile` |
| `proofCheckers` | At least one of `file-quote`, `command-repro`, `browser-walk`, `repo-diff`, without repeats |
| `bounceCap` | How many bounces a cast can have before it is refused |
| `inputsSchema`, `reportSchema` | Optional JSON Schemas for the caster and its report |
| `gitSha` | Optional source revision, 7 to 40 lowercase hexadecimal characters |
| `evalSuite` | Optional relative path to a fixture pack |

`proofCheckers` declares the proof that the caster must check. The House stores the names and does not run the checks.

To register a definition, call `spell_upsert`. Send `inputsSchema` and `reportSchema` as JSON text, not as nested objects.
Each schema can have at most 8 levels below its root, 256 values, and 64 entries in one container.
The `locust-swarm` report schema uses a local `$ref` to stay within that depth. Keep `$defs` with the schema when you serialize it.

## Tools and scope

OMP and the House MCP server expose the same eight tools ([`adapters/core/src/organs.ts`](../adapters/core/src/organs.ts), [`adapters/core/src/catalog.ts`](../adapters/core/src/catalog.ts)).

| Tool | Scope |
|---|---|
| `spell_list` | Room by default, resolved over the House. `house` reads House entries only |
| `spell_upsert` | This room |
| `spell_tier_chains` | Room by default, resolved over the House. `house` reads House entries only |
| `spell_tier_chain_upsert` | This room |
| `spell_cast_evidence` | This room |
| `spell_casts` | This room, or every room of the same operator with `house` |
| `spell_eval_record` | This room |
| `spell_eval_latest` | Exactly one scope. A room does not inherit a House verdict |

A room's entry wins over the House entry with the same name, even when the room's entry is disabled. That is how a room turns off a House spell.
Rooms cannot write House entries.

## Model tiers and honesty

A definition names a capability tier, such as `swarm-cheap` or `verifier-sharp`. It never names a provider or model.
`spell_tier_chain_upsert` binds a tier to an ordered list of model IDs and sets `strict_models`.
The House stores the binding. The caster must choose the models from it.

Each cast reports one honesty value. With several workers, report the worst one:

| Value | Meaning |
|---|---|
| `primary` | Every worker ran on its primary model |
| `disclosed_fallback` | A worker used a fallback, and the report says so |
| `unverifiable` | The harness cannot show which model ran |
| `silent_fallback` | A worker used another model without saying so |

The table runs from best to worst. A later clean worker never erases an earlier bad value.

An `unverifiable` cast is refused under strict models.
Strict is the default: one strict or unbound tier among the spell's roles makes the whole cast strict.

## Casting a spell

1. List the targets before the first worker starts. This is the manifest.
2. Give each worker its role prompt and target.
3. Account for every target as covered or not covered, and give a reason for each target that is not covered.
4. Check every mechanical proof in code. For a file quote, compare the quoted text with the file. Fix or drop the bad ones.
5. Give the verifier a sample of the findings. If there are no findings, give it a sample of the clean targets instead. An empty report needs proof too.
6. If a check fails, repair the gap and verify again, up to `bounceCap`.
7. Clean up any servers, branches, or fixtures that the workflow created.
8. Record the final result with `spell_cast_evidence`.

The report to the caster keeps the findings, the omissions with their reasons, the models used, and the verifier's result.
An inference can appear in a report, but label it. It is not mechanical proof.

### The decision

The House applies these rules in order. The first match decides.

| Condition | Decision |
|---|---|
| Any silent fallback | Refused: `silent_fallback` |
| Unverifiable model under strict models | Refused: `unverifiable` |
| Empty manifest | Refused: `empty_manifest` |
| More bounces than `bounceCap` | Refused: `bounce_limit` |
| Covered plus not covered does not equal the manifest | Retry: `coverage` |
| Any bad quote | Retry: `quotes` |
| Verifier did not pass, or did not take the required sample | Retry: `verify` |
| Primary models and every target covered | **Delivered** |
| Everything else | **Degraded** |

- **Delivered** is a clean pass.
- **Degraded** is usable work with a visible scar: a disclosed fallback, an unverifiable model that the room allows, or a target that was not covered. Do not call it clean.
- **Retry** means that the cast is not finished. It cannot be recorded.
- **Refused** is final. Do not use the result as a delivery.

`spell_cast_evidence` takes the claimed phase (`delivered`, `degraded`, or `refused`), the honesty value, the bounce count, a target digest, the coverage, finding, and bad-quote counts, and the verifier status.
The House works out the phase again from the evidence and the current registry policy.
It rejects a claim that disagrees, and it rejects a cast of a disabled spell.
A stored receipt keeps the policy, evidence, and decision together. Receipts are append-only.

## Evals

An eval asks whether a changed spell is still as good as its baseline.
The House stores the scorecard and derives the verdict. The caller cannot supply a verdict.

A useful fixture pack has:

- small targets with known defects;
- clean targets that catch an over-eager spell;
- an unreadable target and a forced fallback.

Run the spell against the pack outside the House, then call `spell_eval_record`.
The spell must be registered in this room itself. An inherited House entry is not enough.
The scorecard holds three hard checks (`fidelityOk`, `coverageOk`, `fallbackOk`), the trial counts, and the recall and false-positive rates with their baselines.
Rates are whole basis points from 0 to 10,000. `evidence` is the text of a JSON object.

| Verdict | Condition |
|---|---|
| `block` | A hard check failed. With enough trials: one metric got worse and the other did not improve |
| `retry_eval` | The hard checks passed, but there are no trials or fewer than `minTrials` |
| `escalate` | Enough trials, and one metric improved while the other got worse. The operator decides |
| `allow` | Enough trials, and neither metric got worse |

An `allow` is a measurement of the submitted trials. It is only as good as the fixtures behind it.

## The formal gate

[`LAWS.bend`](../laws/spell_gate/LAWS.bend) states the rules and belongs to the operator. Never weaken a law to make a proof pass.
[`spell_gate.bend`](../laws/spell_gate/spell_gate.bend) is the pure model. [`PROOF.bend`](../laws/spell_gate/PROOF.bend) proves the laws about it.
CI checks the proofs with a pinned Bend version, and checks that [`gate.mjs`](../laws/spell_gate/gate.mjs) matches a fresh build of the model.

The Host does not run that JavaScript build. It runs the Rust version of the same rules in Hearth.
The proofs cover the model, not the Rust code, so change both together.

## Before a new spell ships

- Its definition and prompts are in Git, and `spell_upsert` accepts the definition.
- Its tiers are portable, and the room has bound each one.
- Each declared proof checker has code that performs the check.
- A real cast ends as delivered, or as degraded with the reason stated.
- An eval against a fixture pack returns `allow`, or the operator has ruled on an `escalate`.

Agent prompt files alone are not a shipped spell.
