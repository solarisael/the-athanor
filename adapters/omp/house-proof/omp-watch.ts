// The House side of the OMP compat watch. `compat/watch.ts` runs both compat
// smokes on the machine that owns the watch, and leaves its newest receipt in
// the data root of the House. A red receipt is said once in each room session:
// the Keeper sees the row, and the spirit reads it with its next turn.

import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import path from "node:path";

export const WATCH_NOTICE = "athanor-omp-watch";

export type SmokeResult = {
  name: string;
  ok: boolean;
  checks: number;
  failed: Array<{ name: string; detail: string }>;
};

export type WatchReceipt = {
  /** When the smokes ran, UTC. */
  at: string;
  host: string;
  state: "green" | "red";
  omp: { executable: string; version: string | null; size: number; mtimeMs: number };
  /** The commit of origin/main that the smokes ran against. */
  main: string;
  smokes: SmokeResult[];
  /** `at` of the first receipt of this red streak. Null when green. */
  redSince: string | null;
  /** The quest opened for this red streak. Null when green, or when GitHub refused. */
  quest: string | null;
};

// enough: the Linux data-root rule of INSTALL.md. A House that moves its data
// root with ATHANOR_DATA_ROOT, or a Windows House, needs this rule to grow.
export function watchDirectory(): string {
  const state = process.env.XDG_STATE_HOME;
  const stateHome = state && path.isAbsolute(state) ? state : path.join(homedir(), ".local", "state");

  return path.join(stateHome, "athanor", "omp-watch");
}

export function latestReceiptPath(directory = watchDirectory()): string {
  return path.join(directory, "latest.json");
}

/** Null when no receipt exists or the file is not a receipt. Neither costs a session anything. */
export function readReceipt(file: string): WatchReceipt | null {
  let parsed: any;
  try {
    parsed = JSON.parse(readFileSync(file, "utf8"));
  } catch {
    // No file, or a file that is not JSON: both mean "no receipt".
    return null;
  }

  const shaped = (parsed?.state === "green" || parsed?.state === "red")
    && typeof parsed.at === "string" && typeof parsed.main === "string"
    && typeof parsed.omp === "object" && parsed.omp !== null && Array.isArray(parsed.smokes);

  return shaped ? parsed as WatchReceipt : null;
}

export function ompName(receipt: Pick<WatchReceipt, "omp">): string {
  return receipt.omp.version ? `OMP ${receipt.omp.version}` : "OMP of unknown version";
}

const NAMED_FAILURES = 4;

function failedSmokeSummaries(receipt: WatchReceipt): string[] {
  return receipt.smokes.filter((smoke) => !smoke.ok).map((smoke) => {
    const names = smoke.failed.slice(0, NAMED_FAILURES).map((check) => check.name);
    const more = smoke.failed.length - names.length;

    return `${smoke.name} (${names.join(", ")}${more > 0 ? `, ${more} more` : ""})`;
  });
}

export function redNotice(receipt: WatchReceipt): string {
  const failures = failedSmokeSummaries(receipt);

  return [
    "<athanor-attention>",
    `The OMP compat watch on ${receipt.host} is red since ${receipt.redSince}. Its last run was at ${receipt.at}.`,
    `${ompName(receipt)} with the adapter at main ${receipt.main.slice(0, 7)} fails: ${failures.join("; ")}.`,
    receipt.quest ? `Quest: ${receipt.quest}` : "No quest is open for it: GitHub refused the watch.",
    "This is a notice. It asks for no work in this room, and nobody typed it.",
    "</athanor-attention>",
  ].join("\n");
}

const announced = new Set<string>();

/**
 * Says a red receipt once for each session and red streak of this process.
 * The row waits for the next turn and starts none.
 */
export function announceRedWatch(pi: any, session: string, directory = watchDirectory(), ctx?: any): void {
  const receipt = readReceipt(latestReceiptPath(directory));

  if (receipt?.state !== "red") return;

  const streak = `${session}:${receipt.redSince}`;

  if (announced.has(streak)) return;

  announced.add(streak);
  const failures = failedSmokeSummaries(receipt);
  try {
    pi.sendMessage(
      {
        customType: WATCH_NOTICE,
        content: redNotice(receipt),
        display: true,
        details: {
          at: receipt.at,
          redSince: receipt.redSince,
          quest: receipt.quest,
          host: receipt.host,
          ompVersion: ompName(receipt),
          main: receipt.main.slice(0, 7),
          failures,
        },
      },
      { deliverAs: "nextTurn" },
    );
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    console.warn(`[athanor] OMP compat watch notice was not delivered: ${detail}`);
    const questHint = receipt.quest ? ` See ${receipt.quest}.` : " Run bun compat/omp-compat.ts to inspect.";
    ctx?.ui?.notify?.(
      `The Athanor · OMP compat watch: red since ${receipt.redSince}, and the row could not be queued (${detail}).${questHint}`,
      "warning",
    );
  }
}
