# Evidence and reproduction

A proof describes the revision, backend and inputs it exercised. Run from the repository root. Install the [build prerequisites](../INSTALL.md#build-from-source) first. Use disposable data for every runtime proof.

## Tool inventory

Count the exported definitions, not occurrences of `tool(` or the number of command variants:

```sh
bun -e 'import { catalog } from "./adapters/core/src/catalog.ts";
for (const key of ["omp", "mcp", "antigravity"]) {
  const tools = catalog.filter(t => t.surfaces[key]);
  console.log(key, tools.length);
}'
```

Expected: OMP 67, House MCP 59, Antigravity 2. The flags overlap. They say nothing about which backend will accept a call.

## Choose a proof

| Question | Command |
|---|---|
| Do production sources meet the dependency and decision-point rules? | `bun scripts/guardrails.mjs` |
| Does the workspace compile without Clippy warnings? | `cargo clippy --workspace --all-targets --locked -- -D warnings` |
| Do PostgreSQL guards enforce the base schema? | `bash substrate/verify_schema_v1.sh` |
| Do the stores work against disposable services? | `bash substrate/verify_organs.sh` |
| Do the Host and its clients agree? | `bash substrate/verify_host.sh` and `bash substrate/verify_doors.sh` |
| Does the importer preserve the supplied test data? | `bash substrate/verify_import.sh` |
| Can the isolated install recover? | `bash substrate/verify_install.sh` |

## Trace one correction

`crates/akasha/tests/recall.rs` checks the stored result. `crates/dispatch/tests/backends.rs` checks the public read and bounded prepared context after two amendments. `adapters/core/tests/organs.test.ts` checks that corrections and thread neighbors survive the same strict reply. `pulse/tests/panels.test.js` checks that corrections render as literal text.

For a release claim, retain the revision, platform, exact command, backend, passes, skips and failures. Report a migration rehearsal separately from a production cutover. No controlled latency, token savings or model-quality guarantee follows from these checks.
