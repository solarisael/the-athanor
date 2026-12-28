import { execFile } from "node:child_process";
import { constants } from "node:fs";
import { access, readFile, stat } from "node:fs/promises";
import { join, posix } from "node:path";
import { promisify } from "node:util";
import { GateUnavailable, git, repositoryRoot, siteName, type Site } from "../core/src/gate.ts";

const execute = promisify(execFile);
const staged = /^\s*(?:exec\s+)?(?:\S+\/)?athanor\s+gate\s+check\s+--staged\s*$/m;

async function localHook(root: Site, hook: string) {
  try {
    await stat(join(root.directory, ".athanor-proof.toml"));
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return true;
    throw new GateUnavailable(`Cannot inspect the proof contract in ${siteName(root)}.`);
  }

  try {
    await access(hook, constants.X_OK);
    return staged.test(await readFile(hook, "utf8"));
  } catch {
    return false;
  }
}

async function remoteHook(host: string, directory: string, hook: string) {
  const quote = (path: string) => `'${path.replaceAll("'", "'\\''")}'`;
  const contract = quote(posix.join(directory, ".athanor-proof.toml"));
  const file = quote(hook);

  const script = `if test ! -e ${contract}; then echo absent; else echo present; if test -x ${file}; then cat ${file}; fi; fi`;
  try {
    const { stdout } = await execute("ssh", ["-T", "-o", "BatchMode=yes", "--", host, script], { timeout: 6000 });

    return stdout === "absent\n" || staged.test(stdout);
  } catch {
    throw new GateUnavailable(`Cannot inspect the pre-commit hook in ${host}:${directory}.`);
  }
}

async function check(root: Site) {
  const { code, stdout } = await git(["rev-parse", "--path-format=absolute", "--git-path", "hooks"], root);
  if (code || !stdout.trim()) throw new GateUnavailable(`Cannot resolve hooks in ${siteName(root)}.`);

  const hooks = stdout.replace(/\r?\n$/, "");
  const ok = root.host
    ? await remoteHook(root.host, root.directory, posix.join(hooks, "pre-commit"))
    : await localHook(root, join(hooks, "pre-commit"));

  if (!ok) return `Athanor blocked this eval commit: run athanor gate install-hook in ${siteName(root)} first. ` +
    "The executable pre-commit hook must check the draft's private index with athanor gate check --staged.";
}

export async function missingHook(sites: Iterable<Site>) {
  const roots = new Map<string, Site>();
  const found = await Promise.all(Array.from(sites, site => repositoryRoot(site)));

  for (const root of found) {
    if (root) roots.set(siteName(root), root);
  }
  return (await Promise.all(Array.from(roots.values(), check))).find(Boolean);
}
