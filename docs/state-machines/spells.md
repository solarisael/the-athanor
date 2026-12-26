# Spell cast

A cast is one run of a registered spell.
Hearth owns the cast phases, the delivery decision and the evaluation verdict in `crates/hearth/src/machines/spells.rs`.
`crates/spells/src/ledger.rs` stores terminal receipts in PostgreSQL.

## Moves

| From | Event | To |
|---|---|---|
| `running` | `bounce_retry` | `retrying` |
| `running` | `deliver_clean` | `delivered` |
| `running` | `deliver_degraded` | `degraded` |
| `running` | `refuse` | `refused` |
| `retrying` | `resume_attempt` | `running` |
| `retrying` | `refuse` | `refused` |

`delivered`, `degraded` and `refused` are terminal.
The House stores terminal casts only. The runner keeps `running` and `retrying`.

## Delivery decision

The first match decides:

| Order | Evidence | Decision |
|---|---|---|
| 1 | A silent model fallback | refused |
| 2 | An unverifiable model under strict pinning | refused |
| 3 | An empty target manifest | refused |
| 4 | More bounces than the spell allows | refused |
| 5 | Targets that are neither covered nor declared as not covered | retry |
| 6 | A bad quote | retry |
| 7 | A verifier that did not run, failed or took no required sample | retry |
| 8 | The primary model and every target covered | delivered |
| 9 | All other evidence | degraded |

Model honesty only gets worse: `primary`, `disclosed_fallback`, `unverifiable`, `silent_fallback`.
A report with findings needs a sample of the findings. A clean report needs a sample of the clean targets.

## Receipt rules

- The caller sends a terminal phase with runner evidence. The House computes the decision again and refuses a mismatch. A retry is never a receipt.
- Coverage that exceeds the manifest is refused.
- The room must have an active spirit, and its effective spell must be enabled. A disabled room spell hides an enabled House spell.
- Spells and tiers resolve one by one, room before House. A missing tier binding is strict. One strict role makes the cast strict.
- PostgreSQL checks the policy again at insert. The receipt keeps the policy, evidence and decision.
- Cast and evaluation rows are append-only.

## Evaluation verdict

| Order | Evidence | Verdict |
|---|---|---|
| 1 | A failed fidelity, coverage or fallback check | `block` |
| 2 | No trials, or fewer than the minimum | `retry_eval` |
| 3 | Recall not lower and false positives not higher | `allow` |
| 4 | Recall and false positives both higher, or both lower | `escalate` |
| 5 | All other results | `block` |

The House derives the verdict. A caller cannot supply it.
A verdict is a scored result, not a state machine, and does not reach Insula.

## Formal laws

`laws/spell_gate/LAWS.bend` states the cast and evaluation laws, and `laws/spell_gate/PROOF.bend` proves them for the Bend model.
CI checks the proof and the emitted `laws/spell_gate/gate.mjs`.
Rust is a separate implementation. `crates/hearth/tests/machines.rs` checks it with examples of the laws, not with a proof.

See [Spells](../SPELLS.md) for the registry and its commands.

Tests: `crates/hearth/tests/machines.rs`, `crates/spells/tests/postgres.rs`, `crates/dispatch/tests/magic.rs`.
