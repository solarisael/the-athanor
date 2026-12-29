import { execFile } from "node:child_process";
import { existsSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, resolve } from "node:path";
import { redact } from "./turns.ts";

/** A directory here, or on a host that SSH can reach without a prompt. `~` starts a remote home. */
export type Site = { host?: string; directory: string };

/** The gate or Git gave no usable answer. Callers that guard a commit must treat this as a refusal. */
export class GateUnavailable extends Error {}

type Run = { code: number; stdout: string; stderr: string };

// Together with one ref lookup, these stay inside OMP's 30 second hook limit.
const gitTimeoutMs = 6_000;
const gateTimeoutMs = 15_000;

function quote(text: string): string {
  return `'${text.replaceAll("'", `'\\''`)}'`;
}

/**
 * Runs a program at a site. An agent's session can inherit the operator's bypass, on either machine.
 * It covers only what the operator runs, so the gate never sees it here.
 */
function run(program: string, args: string[], { host, directory }: Site, timeout: number): Promise<Run> {
  const [, home, path] = /^(~(?:\/|$))?([^]*)$/.exec(directory) ?? [];
  const remote = [
    `cd ${home ? `"$HOME"/${quote(path)}` : quote(directory)} &&`,
    "env -u ATHANOR_GATE_BYPASS LC_ALL=C", program, ...args.map(quote),
  ].join(" ");
  const [file, argv] = host
    ? ["ssh", ["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=5", "--", host, remote]] as const
    : [program, args] as const;
  const env = { ...process.env, LC_ALL: "C", ATHANOR_GATE_BYPASS: undefined };

  return new Promise((done, fail) => {
    const child = execFile(file, argv, {
      cwd: host ? undefined : directory, env, timeout, maxBuffer: 16 * 1024 * 1024,
    }, (error, stdout, stderr) => {
      if (!error) return done({ code: 0, stdout, stderr });
      if (typeof error.code === "number") return done({ code: error.code, stdout, stderr });

      const cause = error.killed ? "timed out" : "could not start";
      fail(new GateUnavailable(`Athanor gate unavailable: ${program} ${cause} in ${siteName({ host, directory })}`));
    });

    child.stdin?.end();
  });
}

export function siteName({ host, directory }: Site): string {
  return host ? `${host}:${directory}` : directory;
}

function unavailable(site: Site, detail: string): GateUnavailable {
  return new GateUnavailable(`Athanor gate unavailable in ${siteName(site)}: ${detail || "no answer"}`);
}

export type GateResult = { passed: boolean; card: string };

/** Runs `athanor gate`. A failure without a card did not come from the policy, so it is not a verdict. */
export async function gate(args: string[], site: Site): Promise<GateResult> {
  const { code, stdout, stderr } = await run("athanor", ["gate", ...args], site, gateTimeoutMs);
  const token = process.env.ATHANOR_TOKEN;
  const [card, detail] = [stdout, stderr].map(text => (token ? redact(text, token) : text).trim());

  if (code && !card) throw unavailable(site, detail);

  return { passed: code === 0, card: [card, detail].filter(Boolean).join("\n\n") };
}

export function git(args: string[], site: Site): Promise<Run> {
  return run("git", args, site, gitTimeoutMs);
}

/** The worktree that owns a directory, or nothing outside a repository. */
export async function repositoryRoot(site: Site): Promise<Site | undefined> {
  const { code, stdout, stderr } = await git(["rev-parse", "--show-toplevel"], site);

  if (code === 0) return { ...site, directory: stdout.replace(/\r?\n$/, "") };
  if (/not a git repository/i.test(stderr)) return undefined;

  throw unavailable(site, stderr.trim());
}

function roomState(directory: string): boolean {
  const state = resolve(process.env.ATHANOR_STATE_DIR ||
    resolve(process.env.XDG_STATE_HOME || resolve(homedir(), ".local/state"), "athanor"));

  for (let here = resolve(directory); here !== dirname(here); here = dirname(here)) {
    if (here === state || existsSync(resolve(here, ".athanor-room.json"))) return true;
  }
  return false;
}

const missingDirectory = /(?:no such file or directory|can't cd to|cannot find the path)/i;

/** The repository whose edits an agent answers for. */
export async function watchedRoot(site: Site): Promise<Site | undefined> {
  if (!site.host && (!existsSync(site.directory) || roomState(site.directory))) return undefined;

  let root: Site | undefined;
  try {
    root = await repositoryRoot(site);
  } catch (error) {
    if (site.host && error instanceof GateUnavailable && missingDirectory.test(error.message)) return undefined;
    throw error;
  }

  if (!root || root.directory === dirname(root.directory)) return undefined;

  // A dotfiles repository at home does not own everything below it.
  return !root.host && root.directory === resolve(homedir()) ? undefined : root;
}

/** Git status can hide untracked and assume-unchanged paths. Only the disposable index decides. */
export async function unverifiedWarning(root: Site): Promise<string | undefined> {
  const { passed, card } = await gate(["status", "--worktree"], root);

  if (passed) return undefined;

  return `Athanor: UNVERIFIED EDITS in ${siteName(root)}\n${card}\nProve this exact tree with \`athanor gate run\` before you call it done.`;
}

/** Checks each repository once. One that cannot be checked does not hide the others. */
export async function unverifiedEdits(sites: Iterable<Site>) {
  const problems: string[] = [];
  const attempt = async <T>(action: Promise<T>): Promise<T | undefined> => {
    try {
      return await action;
    } catch (error) {
      if (!(error instanceof GateUnavailable)) throw error;
      problems.push(error.message);
    }
  };

  const found = await Promise.all(Array.from(sites, site => attempt(watchedRoot(site))));
  const roots = new Map(found.flatMap(root => root ? [[siteName(root), root] as const] : []));
  const unverified: { root: Site; warning: string }[] = [];

  await Promise.all(Array.from(roots.values(), async root => {
    const warning = await attempt(unverifiedWarning(root));

    if (warning) unverified.push({ root, warning });
  }));

  return { unverified, problems };
}
