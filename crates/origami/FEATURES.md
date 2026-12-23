# origami

The message shapes and provenance books of the House. PostgreSQL holds every body. NATS carries only pointers.

`src/lib.rs` exports five modules: `boats`, `cranes`, `hallways`, `orihon`, and `sea`. Each domain module keeps its own feature list:

- [`src/boats/FEATURES.md`](./src/boats/FEATURES.md)
- [`src/cranes/FEATURES.md`](./src/cranes/FEATURES.md)
- [`src/hallways/FEATURES.md`](./src/hallways/FEATURES.md)
- [`src/orihon/FEATURES.md`](./src/orihon/FEATURES.md)

The Host consumes a Hallway JetStream subject (`crates/host/src/server.rs:2967-3044`), so a NATS lane runs behind a hallway today. The hallways list carries the detail.

### orihon

`pub mod orihon` (`src/orihon/`). Immutable provenance storage and live binary-tree chat compaction.

- `file` and `pg` provide append-only book storage (`append_file`, `read_file`, `export_file`, `next_seq_file`, `append_pg`, `append_pg_in_transaction`, `read_pg`).
- `folds` reads bounded, deterministic exact fold snapshots (`list_pg`, `list_file`).
- `live` owns live binary-tree views for independent chat and compactor compaction windows.
- `redaction` applies shared credential redaction before echo truncation across both stores.
- See [`src/orihon/FEATURES.md`](./src/orihon/FEATURES.md) for the full contract.

### sea

- `payload_digest` names content with SHA-256.
- `idempotency_digest` prefixes each part with its length, so the parts cannot be rearranged.
- `subject_owns` decides subject ownership. A filter that ends with `.>` owns only deeper subjects.
