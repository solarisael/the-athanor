// The OMP compat watch. It runs `omp-compat.ts` and `cutover-smoke.ts` against
// origin/main when the `omp` executable or origin/main changed since the last
// green receipt, and again on each tick while the last receipt is red.
//
//   bun compat/watch.ts --omp <executable>
//
// It runs only from its own clone, <dataRoot>/omp-watch/tree, because it checks
// that clone out at origin/main. `systemd/athanor-omp-watch.timer` is its shift.
// A red run opens one quest on GitHub for each red streak. OMP_WATCH_HOUSE names
// the ssh host of the House when the House lives on another machine: the newest
// receipt is copied there, and the rooms say a red one at session start.
//
// enough: this file runs one tick behind its own changes, because the tick that
// checks out a new main already has the old file loaded. Start the service
// twice by hand when a change to the watch itself must act at once.

import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, realpathSync, renameSync, statSync, writeFileSync } from "node:fs";
import { hostname } from "node:os";
import path from "node:path";
import {
  latestReceiptPath,
  ompName,
  readReceipt,
  watchDirectory,
  type SmokeResult,
  type WatchReceipt,
} from "../house-proof/omp-watch.ts";

type OmpIdentity = WatchReceipt["omp"];
type Output = { ok: boolean; stdout: string; stderr: string };
type Run = Pick<WatchReceipt, "at" | "host" | "omp" | "main" | "smokes">;

const SMOKE_TIMEOUT_MS = 180_000;
const INSTALL_TIMEOUT_MS = 300_000;
const DETAIL_CHARACTERS = 400;

function run(command: string, args: string[], options: { cwd: string; input?: string; timeoutMs?: number }): Output {
  const result = spawnSync(command, args, {
    cwd: options.cwd,
    // An empty stdin, never the caller's: no child may wait for a prompt.
    input: options.input ?? "",
    encoding: "utf8",
    timeout: options.timeoutMs ?? 60_000,
    maxBuffer: 16 * 1024 * 1024,
  });

  return {
    ok: result.status === 0,
    stdout: result.stdout ?? "",
    stderr: `${result.stderr ?? ""}${result.error ? `\n${result.error.message}` : ""}`,
  };
}

const tail = (text: string) => text.trim().slice(-DETAIL_CHARACTERS);

/** True when the last receipt is green for this exact `omp` and this exact main. A red receipt is never settled. */
export function settled(previous: WatchReceipt | null, omp: OmpIdentity, main: string): boolean {
  return previous?.state === "green" && previous.main === main
    && previous.omp.executable === omp.executable && previous.omp.version === omp.version
    && previous.omp.size === omp.size && previous.omp.mtimeMs === omp.mtimeMs;
}

/** One smoke's printed JSON result, reduced to its failed checks. A smoke that printed no result failed. */
export function smokeResult(name: string, output: Output): SmokeResult {
  let checks: Array<{ name?: unknown; ok?: unknown; detail?: unknown }> | null = null;
  try {
    const parsed = JSON.parse(output.stdout);
    if (Array.isArray(parsed?.checks)) checks = parsed.checks;
  } catch {
    // Not JSON: the smoke died before its report. The output tail below says how.
  }

  if (!checks) {
    return { name, ok: false, checks: 0, failed: [{ name: "result", detail: tail(output.stderr || output.stdout) || "the smoke printed no result" }] };
  }

  const failed = checks.filter((check) => check?.ok !== true)
    .map((check) => ({ name: String(check?.name), detail: String(check?.detail ?? "").slice(0, DETAIL_CHARACTERS) }));
  if (!output.ok && failed.length === 0) failed.push({ name: "exit", detail: tail(output.stderr) || "nonzero exit with no failed check" });

  return { name, ok: failed.length === 0, checks: checks.length, failed };
}

/** The receipt of one run. A red streak keeps its first date and its quest; a green run clears both. */
export function receiptFor(previous: WatchReceipt | null, ran: Run): WatchReceipt {
  const red = ran.smokes.some((smoke) => !smoke.ok);
  const streak = red && previous?.state === "red" ? previous : null;

  return {
    ...ran,
    state: red ? "red" : "green",
    redSince: red ? streak?.redSince ?? ran.at : null,
    quest: streak?.quest ?? null,
  };
}

export function questFor(receipt: WatchReceipt, receiptFile: string): { title: string; body: string } {
  const omp = ompName(receipt);
  const main = receipt.main.slice(0, 7);
  const objectives = receipt.smokes.filter((smoke) => !smoke.ok).flatMap((smoke) => [
    `- \`${smoke.name}\` passes against ${omp} // 0%`,
    ...smoke.failed.map((check) => `  - \`${check.name}\`: ${check.detail.replace(/\s+/g, " ")}`),
  ]);
  const proof = receipt.smokes.map((smoke) => `- \`${smoke.name}\`: ${smoke.checks - smoke.failed.length} of ${smoke.checks} checks pass.`);

  return {
    title: `${omp} fails the compat smokes at main ${main}`,
    body: [
      "[Quest Posted]",
      "[Watchman]",
      `[TARGET: \`adapters/omp\` at \`${main}\` · ${omp} (\`${receipt.omp.executable}\`)]`,
      `[Rung by the compat watch on ${receipt.host} at ${receipt.at}]`,
      "",
      "The watchman ran the compat smokes against `origin/main` and came back red. No hand wrote this quest. The receipt did.",
      "",
      "**OBJECTIVES**",
      ...objectives,
      "",
      "**[Proof]**",
      ...proof,
      `- Receipt: \`${receipt.host}:${receiptFile}\`.`,
      "- The watch runs again on each tick while it is red. `latest.json` in the same folder is the newest receipt.",
      "",
      `[Reward: the doors hold on ${omp}, and the rooms stop saying this at every start.]`,
      "",
      "[Who will take it?]",
    ].join("\n"),
  };
}

function usage(message: string): never {
  console.error(`${message}\nusage: bun compat/watch.ts --omp <executable>`);
  process.exit(2);
}

function ompExecutable(argv: string[]): string {
  const flag = argv.indexOf("--omp");
  const value = flag >= 0 ? argv[flag + 1] : undefined;
  if (!value || argv.length !== 2) usage("--omp <executable> is the one argument");

  return path.resolve(value);
}

function identify(executable: string): OmpIdentity {
  const stats = statSync(executable);
  const version = run(executable, ["--version"], { cwd: path.dirname(executable) });
  const named = version.ok ? version.stdout.trim().replace(/^omp\//, "") : "";

  return { executable, version: named || null, size: stats.size, mtimeMs: stats.mtimeMs };
}

/** Puts the clone at origin/main and returns that commit. Throws when origin does not answer: a stale tree proves nothing. */
function freshMain(tree: string): string {
  for (const args of [["fetch", "--quiet", "origin", "main"], ["checkout", "--quiet", "--detach", "FETCH_HEAD"]]) {
    const step = run("git", args, { cwd: tree, timeoutMs: 120_000 });
    if (!step.ok) throw new Error(`git ${args[0]} failed: ${tail(step.stderr)}`);
  }

  return run("git", ["rev-parse", "HEAD"], { cwd: tree }).stdout.trim();
}

function runSmokes(tree: string, executable: string): SmokeResult[] {
  const install = run(process.execPath, ["install", "--frozen-lockfile"], { cwd: tree, timeoutMs: INSTALL_TIMEOUT_MS });
  if (!install.ok) {
    return [{ name: "install", ok: false, checks: 0, failed: [{ name: "bun install", detail: tail(install.stderr) }] }];
  }

  const adapter = path.join(tree, "adapters", "omp");

  return ["omp-compat", "cutover-smoke"].map((name) =>
    smokeResult(name, run(process.execPath, [`compat/${name}.ts`, "--omp", executable], { cwd: adapter, timeoutMs: SMOKE_TIMEOUT_MS })));
}

function openQuest(tree: string, receipt: WatchReceipt, receiptFile: string): string | null {
  const quest = questFor(receipt, receiptFile);
  const created = run("gh", ["issue", "create", "--title", quest.title, "--body-file", "-"], { cwd: tree, input: quest.body });
  if (created.ok) return created.stdout.trim().split("\n").at(-1) ?? null;

  console.error(`[omp-watch] GitHub refused the quest; the next red tick asks again: ${tail(created.stderr)}`);
  return null;
}

function save(directory: string, receipt: WatchReceipt, receiptFile: string): void {
  const text = `${JSON.stringify(receipt, null, 2)}\n`;
  mkdirSync(path.dirname(receiptFile), { recursive: true });
  writeFileSync(receiptFile, text);

  const latest = latestReceiptPath(directory);
  writeFileSync(`${latest}.part`, text);
  renameSync(`${latest}.part`, latest);
}

// enough: the remote path is the default data root of the House machine, and
// one failed copy waits for the next tick. A House with another data root needs
// the path in OMP_WATCH_HOUSE as well.
const HOUSE_COPY = [
  "mkdir -p .local/state/athanor/omp-watch",
  "cat > .local/state/athanor/omp-watch/latest.json.part",
  "mv .local/state/athanor/omp-watch/latest.json.part .local/state/athanor/omp-watch/latest.json",
].join(" && ");

/** Copies the newest receipt to the House once. The `delivered` file holds the `at` of the last receipt that arrived. */
function deliver(house: string, directory: string, receipt: WatchReceipt): boolean {
  const marker = path.join(directory, "delivered");
  if (existsSync(marker) && readFileSync(marker, "utf8") === receipt.at) return true;

  const sent = run("ssh", ["-o", "BatchMode=yes", "-o", "ConnectTimeout=10", "--", house, HOUSE_COPY], {
    cwd: directory,
    input: `${JSON.stringify(receipt, null, 2)}\n`,
  });
  if (sent.ok) writeFileSync(marker, receipt.at);
  else console.error(`[omp-watch] the House at ${house} did not take the receipt; the next tick sends it again: ${tail(sent.stderr)}`);

  return sent.ok;
}

/** Runs both smokes, rings the bell when red, and saves the receipt. */
function record(directory: string, tree: string, previous: WatchReceipt | null, omp: OmpIdentity, commit: string): WatchReceipt {
  const at = new Date().toISOString().replace(/\.\d+Z$/, "Z");
  const receiptFile = path.join(directory, "receipts", `${at.replaceAll(":", "-")}.json`);
  const receipt = receiptFor(previous, { at, host: hostname(), omp, main: commit, smokes: runSmokes(tree, omp.executable) });
  if (receipt.state === "red" && !receipt.quest) receipt.quest = openQuest(tree, receipt, receiptFile);

  save(directory, receipt, receiptFile);
  return receipt;
}

function main(): number {
  const executable = ompExecutable(process.argv.slice(2));
  const directory = watchDirectory();
  const tree = path.join(directory, "tree");
  const here = realpathSync(path.resolve(import.meta.dir, "..", "..", ".."));
  if (!existsSync(tree) || realpathSync(tree) !== here) {
    console.error(`the watch runs only from its own clone at ${tree}; this file is in ${here}`);
    return 2;
  }

  const omp = identify(executable);
  const commit = freshMain(tree);
  const previous = readReceipt(latestReceiptPath(directory));
  const receipt = previous && settled(previous, omp, commit) ? previous : record(directory, tree, previous, omp, commit);

  const house = process.env.OMP_WATCH_HOUSE;
  const delivered = !house || deliver(house, directory, receipt);
  console.log(JSON.stringify({
    ran: receipt !== previous, state: receipt.state, omp: omp.version, main: commit.slice(0, 7),
    failed: receipt.smokes.flatMap((smoke) => smoke.failed.map((check) => `${smoke.name}:${check.name}`)),
    quest: receipt.quest, house: house ?? null, delivered,
  }));

  return receipt.state === "green" && delivered ? 0 : 1;
}

if (import.meta.main) process.exit(main());
