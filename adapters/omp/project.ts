import type { ExtensionContext } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import { createHash } from "node:crypto";
import { readFile, stat } from "node:fs/promises";
import { homedir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { slug, specialty, workStage } from "../core/src/inputs.ts";
import { boundedSessionId } from "../core/src/turns.ts";

export function lessonSessionId(ctx: ExtensionContext) {
  const id = ctx.sessionManager.getSessionId();
  if (ctx.agent.kind !== "sub") return boundedSessionId(id);

  // Advisors share their runner's ID but not its lesson cooldowns.
  const execution = JSON.stringify([id, ctx.agent.kind, ctx.agent.id]);
  return `sub:${createHash("sha256").update(execution).digest("hex")}`;
}

export function projectSessionId(ctx: ExtensionContext) {
  if (ctx.agent.kind === "sub") {
    if ("rootSessionId" in ctx.agent && typeof ctx.agent.rootSessionId === "string" && ctx.agent.rootSessionId) {
      return boundedSessionId(ctx.agent.rootSessionId);
    }
    // Persisted OMP tasks point at the parent's session file. Nested tasks live under
    // its extensionless artifact directory; ordinary forks must not inherit that pin.
    const header = ctx.sessionManager.getHeader();
    if (header?.forkTrigger === "task" && header.parentSession) {
      const root = header.parentSession.match(/(?:^|[/\\])\d{4}-\d\d-\d\dT[\d-]+Z_([^/\\]+?)(?:\.jsonl$|[/\\])/);
      if (root) return boundedSessionId(root[1]);
    }
  }

  return boundedSessionId(ctx.sessionManager.getSessionId());
}

export function familiarFor(ctx: ExtensionContext) {
  if (ctx.agent.kind !== "sub") return;

  return ctx.agent.name.trim() || lessonSessionId(ctx);
}

export function lessonHints(ctx: ExtensionContext) {
  const agent = ctx.agent;
  return {
    specialty: "specialty" in agent ? specialty.safeParse(agent.specialty).data : undefined,
    stage: "stage" in agent ? workStage.safeParse(agent.stage).data : undefined,
  };
}

const maxParents = 16;
const cacheLimit = 1024;
const maxFileBytes = 65_536;

/** Names the project that owns a directory. Remembers each answer, including "none", for one session. */
export class ProjectFinder {
  readonly #projects = new Map<string, string | undefined>();

  constructor(
    private readonly env: Readonly<Record<string, string | undefined>> = process.env,
    private readonly home = resolve(homedir()),
  ) {}

  async find(start: string | undefined): Promise<string | undefined> {
    const override = slug.safeParse(this.env.ATHANOR_PROJECT?.trim()).data;

    if (override || !start) return override;

    const visited: string[] = [];
    let project: string | undefined;

    for (let dir = resolve(start); ; dir = dirname(dir)) {
      if (this.#projects.has(dir)) {
        project = this.#projects.get(dir);
        break;
      }

      // A dotfiles repository at home or root does not own everything below it.
      if (dir === this.home || dir === dirname(dir)) break;

      if (visited.length > maxParents) {
        // A start nearer the repository can still reach it, so remember only this one.
        visited.length = 1;
        break;
      }

      visited.push(dir);
      const root = await rootAt(dir);

      if (root) {
        project = root.project;
        break;
      }
    }

    // A walk can add several directories. Keep the new path together.
    if (this.#projects.size + visited.length > cacheLimit) this.#projects.clear();
    for (const dir of visited) this.#projects.set(dir, project);

    return project;
  }
}

/** The path a file tool names, as written. */
export function namedPath(input: Record<string, unknown>): string | undefined {
  for (const key of ["path", "_path", "file", "file_path", "filePath", "target_file"]) {
    const value = input[key];

    if (typeof value === "string" && value) return value;
  }

  return undefined;
}

/** Nothing for a URL such as ssh:// or local://, which has no directory on this machine. */
export function absolutePath(path: string, cwd: string): string | undefined {
  if (/^[a-z][a-z0-9+.-]+:\/\//i.test(path)) return undefined;

  return resolve(cwd, path.replace(/^~(?=[\\/]|$)/, () => homedir()));
}

// One shell word: quoted parts, escapes and plain characters in any mix.
const word = String.raw`((?:'[^']*'|"[^"]*"|\\.|[^\s'"\\;&|<>()])+)`;
const leadingCd = new RegExp(String.raw`^\s*(?:\(\s*)?cd\s+(?:--\s+)?${word}\s*(?:;|&&|\|\||\n|$)`);
const leadingOption = new RegExp(String.raw`^\s*(?:\w+=\S*\s+)*[\w./-]+\s+(?:-\S+\s+)*?-C\s+${word}`);

/** The directory a command moves to first, through `cd <dir>` or an option such as `git -C <dir>`. */
export function commandDirectory(command: string): string | undefined {
  const written = (leadingCd.exec(command) ?? leadingOption.exec(command))?.[1];
  const path = written
    ?.replace(/'([^']*)'|"([^"]*)"|\\(.)/g, (_, single, double, escaped) => single ?? double ?? escaped)
    .replace(/^\$(?:HOME|\{HOME\})(?=\/|$)/, "~");

  // Only a shell can expand variables, globs and `cd -`. In `diff -C 3` the number counts lines.
  return path && !/[$`*?]|^(?:-|\d+)$/.test(path) ? path : undefined;
}

/** A root ends the search even when its name makes no valid slug. */
async function rootAt(dir: string): Promise<{ project: string | undefined } | undefined> {
  const named = slug.safeParse((await readSmall(join(dir, ".athanor-project")))?.trim());

  if (named.success) return { project: named.data };

  // A missing or unreadable .git both mean that the search goes on above.
  const git = await stat(join(dir, ".git")).catch(() => undefined);

  if (!git) return undefined;

  return { project: toSlug(git.isFile() ? await linkedRepository(dir) : basename(dir)) };
}

/** Worktrees and submodules keep a .git file. Their repository names the project, not their own directory. */
async function linkedRepository(root: string): Promise<string> {
  const pointer = await readSmall(join(root, ".git"));
  const target = pointer?.match(/^gitdir:[ \t]*(.+?)\s*$/m)?.[1];

  if (!target) return basename(root);

  const gitDir = resolve(root, target);
  // Only a worktree has a commondir file. It points at the main repository.
  const common = resolve(gitDir, (await readSmall(join(gitDir, "commondir")))?.trim() ?? ".");
  const config = await readSmall(join(common, "config"));

  return repositoryName(originUrl(config ?? "") ?? common);
}

function originUrl(config: string): string | undefined {
  const origin = config.split(/^[ \t]*(?=\[)/m).find(section => section.startsWith('[remote "origin"]'));

  return origin?.match(/^[ \t]*url[ \t]*=[ \t]*"?([^"\r\n]+?)"?[ \t]*\r?$/m)?.[1];
}

/** Reads a remote URL or a Git directory: both end in `name`, `name.git` or `name/.git`. */
function repositoryName(location: string): string {
  return location.replace(/[\\/]*(?:\.git)?[\\/]*$/i, "").split(/[\\/:]/).at(-1) ?? "";
}

function toSlug(name: string): string | undefined {
  return slug.safeParse(name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "")).data;
}

/** Missing, unreadable, oversized and special files all read as nothing. */
async function readSmall(path: string): Promise<string | undefined> {
  const file = await stat(path).catch(() => undefined);

  if (!file?.isFile() || file.size > maxFileBytes) return undefined;

  return readFile(path, "utf8").catch(() => undefined);
}
