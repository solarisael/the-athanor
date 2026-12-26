# Release activation

An installation root has one `current` pointer to a verified release.
Hearth owns the phases in `crates/hearth/src/machines/install.rs`.
`crates/install-journal/src/lib.rs` drives them, and `crates/release-store/src/lib.rs` writes the files.

## Moves

| From | Event | To |
|---|---|---|
| `idle` | `begin_stage` | `staging` |
| `staging` | `backup_done` | `backed_up` |
| `staging` | `abort` | `failed` |
| `backed_up` | `begin_activate` | `activating` |
| `backed_up` | `begin_rollback` | `rolling_back` |
| `activating` | `commit` | `committed` |
| `activating` | `begin_rollback` | `rolling_back` |
| `rolling_back` | `rollback_done` | `rolled_back` |
| `rolling_back` | `abort` | `failed` |

`committed`, `rolled_back` and `failed` are terminal for one change.
Each install, update, rollback or uninstall starts a new journal record at `idle`.

## Rules

- One process holds the exclusive install lock from open to close. A second process fails at once.
- The journal reaches disk before each action. A journal that does not replay to its stored phase is refused.
- `backed_up` needs a durable backup. It names the previous version and its manifest digest, or states that no release was active.
- `activating` comes before the atomic pointer change. `committed` follows it.
- Each open recovers interrupted work. It verifies the previous release, restores the pointer or its absence, and records `rolled_back`.
- If recovery cannot save the backup or restore safely, the journal records `failed` with a diagnostic when it can still write. A failed journal needs repair and blocks every later open.
- Recovery never replaces a pointer that names neither side of the change.
- Rollback restores the release before a committed update, once. It is not a toggle.
- Uninstall removes the pointer. It keeps release directories and user data.
- An update needs a newer version and keeps the storage mode, `vault` or `postgres`.

For the commands, see [Install](../../INSTALL.md).

Tests: `crates/install-journal/tests/recovery.rs`, `crates/install-engine/tests/lifecycle.rs`, `substrate/verify_install.sh`.
