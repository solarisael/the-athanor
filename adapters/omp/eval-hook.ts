import { constants } from "node:fs";
import { access, readFile, stat } from "node:fs/promises";
import { join } from "node:path";
import { GateUnavailable, git, repositoryRoot, siteName, type Site } from "../core/src/gate.ts";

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

async function check(root: Site) {
  const { code, stdout } = await git(["rev-parse", "--path-format=absolute", "--git-path", "hooks"], root);
  if (code || !stdout.trim()) throw new GateUnavailable(`Cannot resolve hooks in ${siteName(root)}.`);

  const hooks = stdout.replace(/\r?\n$/, "");
  const ok = await localHook(root, join(hooks, "pre-commit"));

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
