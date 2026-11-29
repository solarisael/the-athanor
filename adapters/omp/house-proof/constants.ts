// OMP Athanor constants.
// Values only: paths, timeouts, filenames, and stable runtime defaults.

export const DIAGNOSTIC_TIMEOUT_MS = 8000;
// One budget for the whole context hook; Recall gets it minus a 500 ms commit
// reserve. Measured 2026-09-22..25 (kodo, Insula): the substrate's own recall
// spends up to 3 s on an embed stall by design, then 0.8-4.1 s on the lexical
// lane, so a 4.5 s share cut 41 of 259 recalls (16%); completed recalls ran
// p50 1.1 s, p95 3.4 s. 8 s covered the substrate's designed ceiling on
// Windows. Since 2026-10-08 the embed bound is 20 s (`RECALL_EMBED_TIMEOUT`,
// crates/akasha/src/config.rs), which is longer than this budget. Sol set
// 12 s for every platform on 2026-11-21 and 20 s on 2026-11-28. OMP stops a
// `context` handler at 30 s (`EXTENSION_HANDLER_TIMEOUT_MS`), so this stays
// below it. The Host uses the earlier deadline, so `CONTEXT_BUDGET_MS` in
// crates/host/src/server/context_session.rs must hold the same value.
export const AUTOMATIC_CONTEXT_IO_TIMEOUT_MS = 20_000;
export const WRITE_TIMEOUT_MS = 300_000;
// Turn-end conversation capture. It shares PostgreSQL with every other room's
// writes; a post-write pg_dump (first boat of the day) pins the database for
// ~25 s on this machine. 30 s is the shell-command ceiling in sendHostCommand.
export const CAPTURE_TIMEOUT_MS = 30_000;
export const TRANSCRIPT_DEBUG_LOG = "athanor-transcript-debug.jsonl";
export const HOUSE_STATE_FILENAME = "athanor-house-state.json";
// Room-local, operation-scoped Docket write capability. Never a schema field.
export const ROOM_CAPABILITY_FILENAME = "room-capability";
