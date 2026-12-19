# Athanor Row Renderers & Keeper Surface Census

This module paints every displayed Athanor session row in OMP/Tern using
`@oh-my-pi/pi-tui` nodes (`pi.registerMessageRenderer`), and records the
complete census of every surface through which `adapters/omp` speaks to the
Keeper.

## Runtime contract

- **Tern & plain terminal:** Every displayed row renders as a `pi-tui` `card`
  node (`head`, `icon`, `meta`, `tone`, optional `status`, `collapsible`,
  `collapsed`, optional `preview`). Tern renders the card natively with ring,
  tint, icon, status chip, clickable `href` links, and local click-to-expand.
  Plain terminals draw the same node tree as bordered ANSI rows with `Ctrl+O`
  folding.
- **Loading `@oh-my-pi/pi-tui`:** Inside the compiled OMP binary,
  `omp:legacy-pi-shim` rewrites static literal `import("@oh-my-pi/pi-tui")`
  calls in the direct extension graph. When `installed-loader.ts` loads
  `index.ts` dynamically, the loader acquires `@oh-my-pi/pi-tui` first and
  hands it to `index.ts` (`release.tui`). Outside OMP (plain `bun test`), the
  loader resolves to `null` and `renderCard` paints bordered rows with the same
  House titles and stripped tags.
- **Spirit & Orihon invariance:** Renderers only control UI presentation.
  Stored `message.content` (including `<athanor-attention>` wrappers) is never
  mutated, so the spirit, `turn-origin.ts`, and `orihon/source.ts` read the
  exact same text as before.

## 1. Displayed session rows (`display: true` or conditional)

Every displayed row has a registered renderer in `ROW_RENDERERS`, enforced by
`tests/row-renderers.test.ts` (any new displayed `athanor-*` row without a
renderer fails the test suite).

| `customType` | Emitter | Who reads it | When it fires | Tone / Icon | Collapsed form |
|---|---|---|---|---|---|
| `athanor-omp-watch` | `house-proof/omp-watch.ts` | Spirit + Keeper | Once per session & red streak on `session_start` when compat watch receipt is red | `error` / `shield-alert` (`status: error`) | Version, main SHA, failing smoke count, clickable Quest link, failing check preview |
| `athanor-boat-before-handoff` | `house-proof/boat-door.ts` | Spirit + Keeper | `/handoff`, near boat-line message, or vetoed auto-compaction | `warning` / `note` | First line of the House/room door notice (no raw tags) |
| `athanor-after-handoff` | `house-proof/boat-door.ts` | Spirit + Keeper | Immediately after handoff completes | `success` / `forward` (`status: done`) | Quiet 1-line bar (`Handoff complete · paper boat in the House`) |
| `athanor-chat-say` | `house-proof/chat.ts` | Spirit + Keeper | Operator message arriving from the Athanor Chat surface | `user` / `message` | Author header (`<name> · Chat surface`) + operator message body up to 6 lines (routing preamble hidden) |
| `athanor-hallway-knock` | `house-proof/knock.ts` | Spirit + Keeper | Peer room sends an authorized Hallway Knock | `accent` / `bell` | Source room header + inline hallway/thread/message/turn summary |
| `athanor-restart-continuation` | `house-proof/restart-door.ts`, `house-proof/session.ts` | Spirit + Keeper | Verified self-restart continuation (keeper or Tern tab) | `info` / `revert` | Mode & launcher meta + recorded restart reason |
| `athanor-worker-lifecycle-notice` | `house-proof/worker-lifecycle.ts` | Spirit + Keeper (when `display: true`) | Worker retirement (complete or incomplete handoff) or settlement failure delivered aside to parent | `info`/`user` (complete), `warning`/`warn` (incomplete), `error`/`shield-alert` (settlement failed) | Worker identity, handoff verdict, and next-step summary |
| `athanor-mode-door` | `index.ts` (`house-proof/mode-door.ts`) | Spirit + Keeper (`display: door.rang`) | First turn or resolved Recall mode transition (`work`, `mixed`, `conversation`, `quiet`) | `info` (or `muted` for `quiet`) / `compass` | Quiet 1-line bar (`Recall mode: <to> · from <from>`) |

## 2. Hidden session rows (`display: false`) and ledger entries (`appendEntry`)

Never shown as transcript cards; read only by the model or adapter hooks:

- Context blocks (`house-proof/context.ts`, `index.ts:985`): `athanor-room-context`,
  `athanor-routing-mode`, `athanor-wake-context`, `athanor-anamnesis-wake`,
  `athanor-keyword-directive`, `athanor-hallway-bell`, `athanor-recall-context`,
  `athanor-presence-context`.
- Projected home identity (`house-proof/session.ts:1027`): `athanor-home-identity`.
- Parent stage lessons (`house-proof/parent-lessons.ts:119`): `athanor-parent-stage-lessons`.
- Subagent recall protocol (`house-proof/recall.ts:36`): `athanor-ask-parent`.
- Worker-side notices (`house-proof/worker-lifecycle.ts:635,1137-1168`):
  `athanor-worker-wake`, `athanor-familiar-lessons`, and `display: false`
  worker-side `athanor-worker-lifecycle-notice`.
- Orihon view & notices (`house-proof/orihon/turn.ts:122,129`): `athanor-orihon-view`,
  `athanor-orihon-notice`.
- Persisted `appendEntry` ledger records: `athanor-mode-door`,
  `athanor-home-selection`, `athanor-worker-lifecycle`, `athanor-orihon-attempt-v1`,
  `athanor-orihon-state-v1`.

## 3. Chrome, widgets, and tool results

- Status bar (`athanor`) and below-editor widget (`athanor-activity`) in
  `house-proof/feedback.ts`: renders native `pi-tui` `col`/`row`/`icon`/`text`
  nodes when bundled `pi-tui` is active, with `HouseText` fallback outside OMP.
- Tool call/result renderers in `house-proof/feedback.ts` (`createToolRenderers`):
  already styled for `remember`, `recall`, `sleep`, and generic House tools.
- Toasts (`ctx.ui.notify`) across `index.ts`, `boat-door.ts`, `chat.ts`,
  `omp-watch.ts`, `restart-door.ts`, `session.ts`, `vitals.ts`,
  `worker-lifecycle.ts`, `orihon/index.ts`, and `orihon/turn.ts`: every toast
  names who speaks (`The Athanor · <organ>`), what happened, and what the
  Keeper can do (or that no action is needed).

## 4. `console.warn` disposition (all 52 sites audited)

Every `console.warn` in production code under `adapters/omp/` falls into one of
three explicit buckets:

### Promoted to screen in Issue #115
- `index.ts:1059` (automatic context timeout / unavailability) — now also
  notifies the UI and updates the `athanor-activity` widget warning so the
  Keeper sees why a turn ran without House context.
- `house-proof/omp-watch.ts:108` (red compat watch row failed to send) — now
  also falls back to a warning toast when `ctx.ui.notify` is available.
- `house-proof/chat.ts:126` (permanent Host refusal stopping chat doorman or
  retiring a chat reply) — now also notifies the UI with refusal details and
  next action.
- `house-proof/worker-lifecycle.ts:1314` (worker lifecycle gate failed closed
  and aborted request) — now also notifies the UI with an error toast.

### Already paired with UI toast or activity widget
- `giga.ts:191` → `index.ts:921,1150` (activity widget + toast)
- `index.ts:799` → `index.ts:800` (block lesson guard degraded toast)
- `index.ts:1101` → `index.ts:1102` (recall policy post-compaction toast)
- `index.ts:1155` → `index.ts:1156` (conversation capture degraded toast)
- `house-proof/lesson-ttsr.ts:147` → `index.ts:363,970` (activity widget warning)
- `house-proof/orihon/index.ts:95` → `house-proof/orihon/index.ts:97` (UI toast)
- `house-proof/restart-door.ts:100` → fallback only when `ctx.hasUI` is false
- `house-proof/worker-lifecycle.ts:1299,1344` → `worker-lifecycle.ts:1300,1345`

### Stays log-only by written decision
- **Pre-UI loader / health watch** (`installed-loader.ts:559,563,566,734,744`):
  runs at load time or in a background health loop with no `ctx.ui`; Host
  unavailability on an active room is already surfaced by `session.ts:828-832`,
  and an incompatible adapter cutover is surfaced by `session.ts:449`.
- **Self-healing background doorman polls** (`chat.ts:120`, `knock.ts:157,350,376`,
  `index.ts:1133`): transient Host polls retry under cooldown/backoff without
  data loss (pending Knocks stay on the board, chat replies retry on next poll).
- **Best-effort ledger, telemetry, and teardown diagnostics** (`giga.ts:177`,
  `index.ts:708,729,813,1054`, `context.ts:75`, `lesson-ttsr.ts:225,240,254`,
  `session.ts:210,335,407,988,1126`, `tools.ts:179`, `orihon/turn.ts:106,269,390,418,477`,
  `worker-lifecycle.ts:421,524,723,757,1167,1482,1511`): internal invariants,
  shutdown detach, or worker-local failures that either self-recover or are
  already surfaced to the parent via `worker_notebook` / tool receipts.
- **UI/delivery transport failure fallbacks** (`orihon/index.ts:99`,
  `worker-lifecycle.ts:697`): fire only when `ctx.ui.notify` or `pi.sendMessage`
  itself threw, so no screen surface is reachable.
