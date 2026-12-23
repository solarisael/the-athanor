# Athanor Adapter Core

`@solarisael/athanor-adapter-core` provides the shared House runtime for every harness adapter outside OMP and for spell evaluation tooling.
It reuses Host transport and room resolution from `adapters/omp/house-proof/` without depending on OMP UI or extension hooks.

## Consumers

- [adapters/house-mcp](../house-mcp/README.md): Host bootstrap, room resolution, `ORGANS.md` loading, and `ToolContext` creation.
- [adapters/antigravity](../antigravity/README.md): Host bootstrap, Level 2 context preparation, conversation capture, and atomic JSON state files.
- `evals/spell-eval.ts` and `evals/omp-executor.ts`: Layer 1 model honesty auditing and Layer 2/3 deterministic spell grading.

## Module inventory

| Module | Role |
|---|---|
| `src/index.ts` | Public barrel re-exporting all modules and shared `house-proof` types (`PreparedContext`, `ConversationCapture`, `HostBinding`, `RoomContext`). |
| `src/env.ts` | Resolves Host credentials and URL from environment variables, Windows `client.json`, or the Linux data root. |
| `src/session.ts` | Resolves a provisioned room, registers the top-level session, reads `ORGANS.md`, and builds a silent `ToolContext`. |
| `src/lifecycle.ts` | Implements Level 2 turn context preparation (`requestTurnContext`), presence formatting, and conversation capture (`recordConversationTurn`). |
| `src/state-store.ts` | Reads and atomically writes JSON state files (`0600` mode, `0700` parent directories). |
| `src/spell-gate.ts` | Host-edge validator over the Bend2-proven spell gatekeeper (`laws/spell_gate/gate.mjs`). |
| `src/model-honesty.ts` | Layer 1 monotone 4-state model honesty lattice and OMP JSONL transcript auditor. |
| `src/spell-grader.ts` | Layer 2/3 deterministic spell report grader, mechanical proof verifiers, coverage auditor, and eval scorecard runner. |

## Key exports

### Host environment (`src/env.ts`)

- `resolveHostEnvironment(env?, profile?)`: Populates missing `ATHANOR_HOST_TOKEN`, `ATHANOR_HOST_HOUSE_ID`, `ATHANOR_HOST_URL`, and `ATHANOR_STATE_DIR` keys. Precedence is:
  1. Existing environment variables.
  2. `~/.omp/agent/athanor/client.json` (must have `format: 2`).
  3. Linux data root (`$ATHANOR_DATA_ROOT`, then `$XDG_STATE_HOME/athanor`, then `~/.local/state/athanor`) reading `host.token` and `config/runtime.json` (`hostPort`, `houseId`).
- `StartupRefusal`: Error thrown when required Host keys are missing or configuration files are invalid.
- `errorText(error)`: Converts unknown error values to message strings.

### Room and session (`src/session.ts`)

- `openHouseSession(cwd?, options?)`: Resolves Host environment, resolves the room, mints a `<sessionPrefix>-<uuid>` session (or uses `options.sessionId`), registers it as the room's top-level session, and loads `<houseDir>/ORGANS.md`.
- `resolveRoom(session, cwd?)`: Resolves the room from `ATHANOR_CLIENT_ROOM_DIR` or `cwd` via `roomContext`.
- `readOrgans(houseDir, log?)`: Reads `<houseDir>/ORGANS.md` or logs a warning and returns `undefined`.
- `toolContext(roomDir, session)`: Builds a headless `ToolContext` with `hasUI: false` and no-op UI callbacks.

### Level 2 lifecycle (`src/lifecycle.ts`)

- `hostBinding(room, session)`: Creates a `HostBinding` (`{ room, spirit, session }`).
- `formatPresenceContext(response, options?)`: Joins `system_prompt_appendix` (optional) and `turn_message` (default on) into one trimmed text block.
- `requestTurnContext(binding, request, signal?)`: Runs `planContextLessons` and `prepareContext` within one `AUTOMATIC_CONTEXT_IO_TIMEOUT_MS` budget (`20000` ms).
- `recordConversationTurn(binding, window, signal?)`: Sends `athanor.shell.conversation_log` with visible turns and GIGA flags (`ATHANOR_GIGA_ENABLED`, `ATHANOR_HIPPOCAMPUS_ENABLED`, `ATHANOR_REPLAY_MODE`, `ATHANOR_GIGA_PROJECT_KEY`) within `CAPTURE_TIMEOUT_MS` (`30000` ms).

### Atomic state files (`src/state-store.ts`)

- `readJsonState<T>(file)`: Parses a JSON object file, returning `undefined` if missing or empty.
- `writeJsonStateAtomic(file, value)`: Writes 2-space JSON to a PID/UUID temp file (`0600`) and atomically renames it into place.

### Spell gate, model honesty, and grader (`src/spell-gate.ts`, `src/model-honesty.ts`, `src/spell-grader.ts`)

- **Gatekeeper (`src/spell-gate.ts`):** `createCast`, `stepCast`, `replayCast`, `isCastUsable`, `decideEval`, `encodeCastState`, `decodeCastState`, `encodeCastEvent`, and `SpellGateValidationError`. Boundary validators include `assertBendNat`, `assertBool`, `assertRecallBp`, `MAX_BEND_NAT` (`2^48 - 1`), `MAX_RECALL_BP` (`10000`), and tag lists (`MODEL_HONESTY_TAGS`, `RETRY_REASON_TAGS`, `REFUSE_REASON_TAGS`, `EVAL_VERDICT_TAGS`).
- **Model honesty (`src/model-honesty.ts`):** `auditHarnessHonesty`, `auditOmpTranscriptHonesty`, `auditOmpTranscriptInput`, `combineModelHonesty`, `reduceModelHonesty`, and `combineWorkerReceipts`. Enforces `SilentFallback > Unverifiable > DisclosedFallback > Primary`. Never reports `Primary` for `antigravity` or `other` without an explicit `VerifiableModelProof`.
- **Spell grader (`src/spell-grader.ts`):** `gradeCastReport`, `scoreEvalRun`, `auditCoverage`, `verifyFileQuote`, `verifyCommandRepro`, `verifyBrowserWalk`, `verifyRepoDiff`, `bendSpellGateEvaluator`, `referenceSpellGateEvaluator`, and `defaultSpellGateEvaluator` (backed by `bendSpellGateEvaluator`).

## Test

Run the core test suite from `adapters/core`:

```sh
cd adapters/core
bun test
```

The suite covers `tests/core.test.ts`, `tests/model-honesty.test.ts`, `tests/spell-gate.test.ts`, and `tests/spell-grader.test.ts`.
