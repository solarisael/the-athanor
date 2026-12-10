// The OMP compat watch: when a tick runs the smokes again, what one red streak
// carries, what the quest and the room notice say, and how often a room says it.

import { afterEach, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { questFor, receiptFor, settled, smokeResult } from "../compat/watch.ts";
import { announceRedWatch, latestReceiptPath, WATCH_NOTICE, type SmokeResult, type WatchReceipt } from "../house-proof/omp-watch.ts";

const MAIN = "b25940213164b69ef2e3e20cdbec63d7066f1ded";
const QUEST = "https://github.com/solarisael/the-athanor/issues/900";
const omp = { executable: "/home/keeper/.local/bin/omp", version: "19.5.0", size: 318724272, mtimeMs: 1796733639209.5 };
const cutover: SmokeResult = { name: "cutover-smoke", ok: true, checks: 5, failed: [] };
const compatRed: SmokeResult = {
  name: "omp-compat", ok: false, checks: 26,
  failed: [{ name: "probe.boat_door_session", detail: "session lacks compact" }],
};
const ran = (at: string, smokes: SmokeResult[]) => ({ at, host: "athanor-tower", omp, main: MAIN, smokes });
const green = receiptFor(null, ran("2026-12-10T18:00:00Z", [{ ...compatRed, ok: true, failed: [] }, cutover]));

const dirs: string[] = [];
afterEach(() => { for (const dir of dirs.splice(0)) rmSync(dir, { recursive: true, force: true }); });

function house(latest: string | null): string {
  const dir = mkdtempSync(path.join(tmpdir(), "omp-watch-"));
  dirs.push(dir);
  if (latest !== null) writeFileSync(latestReceiptPath(dir), latest);

  return dir;
}

function room() {
  const sent: Array<{ message: any; options: any }> = [];

  return { sent, pi: { sendMessage: (message: any, options: any) => { sent.push({ message, options }); } } };
}

test("a green receipt settles only its own omp and its own main", () => {
  expect(green.state).toBe("green");
  expect(settled(green, omp, MAIN)).toBe(true);

  expect(settled(green, { ...omp, version: "19.5.1" }, MAIN)).toBe(false);
  // The same version built again is another executable.
  expect(settled(green, { ...omp, mtimeMs: omp.mtimeMs + 1 }, MAIN)).toBe(false);
  expect(settled(green, { ...omp, size: omp.size + 1 }, MAIN)).toBe(false);
  expect(settled(green, omp, "0000000000000000000000000000000000000000")).toBe(false);
  expect(settled(null, omp, MAIN)).toBe(false);
});

test("a red receipt is never settled, so the watch runs again on each tick", () => {
  const red = receiptFor(null, ran("2026-12-10T18:00:00Z", [compatRed, cutover]));

  expect(red.state).toBe("red");
  expect(settled(red, omp, MAIN)).toBe(false);
});

test("one red streak keeps its first date and its one quest, and a green run clears both", () => {
  const first = receiptFor(green, ran("2026-12-10T19:00:00Z", [compatRed, cutover]));
  expect(first).toMatchObject({ state: "red", redSince: "2026-12-10T19:00:00Z", quest: null });

  const second = receiptFor({ ...first, quest: QUEST }, ran("2026-12-10T20:00:00Z", [compatRed, cutover]));
  expect(second).toMatchObject({ state: "red", at: "2026-12-10T20:00:00Z", redSince: "2026-12-10T19:00:00Z", quest: QUEST });

  const mended = receiptFor(second, ran("2026-12-10T21:00:00Z", [cutover]));
  expect(mended).toMatchObject({ state: "green", redSince: null, quest: null });

  const again = receiptFor(mended, ran("2026-12-11T09:00:00Z", [compatRed]));
  expect(again).toMatchObject({ state: "red", redSince: "2026-12-11T09:00:00Z", quest: null });
});

test("a smoke is green only when it exits zero and every printed check passed", () => {
  const report = (checks: unknown[]) => JSON.stringify({ ok: true, checks });
  const pass = { name: "launch", ok: true, detail: "started" };
  const fail = { name: "probe.boat_door_session", ok: false, detail: "session lacks compact" };

  expect(smokeResult("omp-compat", { ok: true, stdout: report([pass, pass]), stderr: "" }))
    .toEqual({ name: "omp-compat", ok: true, checks: 2, failed: [] });
  expect(smokeResult("omp-compat", { ok: false, stdout: report([pass, fail]), stderr: "" }))
    .toEqual({ name: "omp-compat", ok: false, checks: 2, failed: [{ name: fail.name, detail: fail.detail }] });
  // A failed check outranks a zero exit, and a nonzero exit outranks a clean report.
  expect(smokeResult("omp-compat", { ok: true, stdout: report([fail]), stderr: "" }).ok).toBe(false);
  expect(smokeResult("omp-compat", { ok: false, stdout: report([pass]), stderr: "killed" }))
    .toEqual({ name: "omp-compat", ok: false, checks: 1, failed: [{ name: "exit", detail: "killed" }] });
});

test("a smoke that printed no report is red and says how it died", () => {
  const died = smokeResult("cutover-smoke", { ok: false, stdout: "", stderr: "error: unknown option --no-tools\n" });

  expect(died).toEqual({ name: "cutover-smoke", ok: false, checks: 0, failed: [{ name: "result", detail: "error: unknown option --no-tools" }] });
});

test("the quest names the OMP version, the commit, and each failed check", () => {
  const red = receiptFor(null, ran("2026-12-10T19:00:00Z", [compatRed, cutover]));
  const quest = questFor(red, "/state/athanor/omp-watch/receipts/2026-12-10T19-00-00Z.json");

  expect(quest.title).toBe("OMP 19.5.0 fails the compat smokes at main b259402");
  expect(quest.body).toContain("- `omp-compat` passes against OMP 19.5.0 // 0%\n  - `probe.boat_door_session`: session lacks compact");
  expect(quest.body).not.toContain("`cutover-smoke` passes against");
  expect(quest.body).toContain("- `omp-compat`: 25 of 26 checks pass.\n- `cutover-smoke`: 5 of 5 checks pass.");
  expect(quest.body).toContain("athanor-tower:/state/athanor/omp-watch/receipts/2026-12-10T19-00-00Z.json");

  const unnamed = questFor({ ...red, omp: { ...omp, version: null } }, "r.json");
  expect(unnamed.title).toBe("OMP of unknown version fails the compat smokes at main b259402");
});

test("a room says a red receipt once for each session, on the next turn, and starts no turn", () => {
  const red: WatchReceipt = { ...receiptFor(null, ran("2026-12-10T19:00:00Z", [compatRed, cutover])), quest: QUEST };
  const dir = house(JSON.stringify(red));
  const { pi, sent } = room();

  announceRedWatch(pi, "session-once", dir);
  announceRedWatch(pi, "session-once", dir);
  expect(sent).toHaveLength(1);
  expect(sent[0].options).toEqual({ deliverAs: "nextTurn" });
  expect(sent[0].message).toMatchObject({ customType: WATCH_NOTICE, display: true });
  expect(sent[0].message.content).toContain("on athanor-tower is red since 2026-12-10T19:00:00Z");
  expect(sent[0].message.content).toContain("OMP 19.5.0 with the adapter at main b259402 fails: omp-compat (probe.boat_door_session).");
  expect(sent[0].message.content).toContain(`Quest: ${QUEST}`);

  announceRedWatch(pi, "session-other", dir);
  expect(sent).toHaveLength(2);

  // A later tick of the same streak has a new date and is the same news.
  writeFileSync(latestReceiptPath(dir), JSON.stringify(receiptFor(red, ran("2026-12-10T20:00:00Z", [compatRed, cutover]))));
  announceRedWatch(pi, "session-once", dir);
  expect(sent).toHaveLength(2);
});

test("a room says nothing for a green receipt, no receipt, or a file that is not a receipt", () => {
  const { pi, sent } = room();

  announceRedWatch(pi, "session-quiet", house(JSON.stringify(green)));
  announceRedWatch(pi, "session-quiet", house(null));
  announceRedWatch(pi, "session-quiet", house("{\"state\":\"red\""));
  announceRedWatch(pi, "session-quiet", house(JSON.stringify({ state: "red" })));

  expect(sent).toEqual([]);
});

test("a notice that names many failed checks stays one line long", () => {
  const many: SmokeResult = {
    name: "omp-compat", ok: false, checks: 26,
    failed: ["a", "b", "c", "d", "e", "f"].map((name) => ({ name, detail: "" })),
  };
  const dir = house(JSON.stringify(receiptFor(null, ran("2026-12-10T19:00:00Z", [many]))));
  const { pi, sent } = room();

  announceRedWatch(pi, "session-many", dir);

  expect(sent[0].message.content).toContain("fails: omp-compat (a, b, c, d, 2 more).");
  expect(sent[0].message.content).toContain("No quest is open for it: GitHub refused the watch.");
});
