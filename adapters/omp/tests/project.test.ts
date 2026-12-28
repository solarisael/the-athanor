import { afterAll, beforeAll, expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { AgentHints } from "../frontmatter.ts";
import { commandDirectory, ProjectFinder } from "../project.ts";

let home: string;

beforeAll(() => { home = realpathSync(mkdtempSync(join(tmpdir(), "omp-project-"))); });
afterAll(() => rmSync(home, { recursive: true, force: true }));

function git(cwd: string, ...args: string[]) {
  execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@example.com", ...args], {
    cwd, stdio: "pipe", env: { ...process.env, GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_NOSYSTEM: "1" },
  });
}

function directory(...parts: string[]): string {
  const path = join(home, ...parts);
  mkdirSync(path, { recursive: true });

  return path;
}

/** A repository with one commit and a linked worktree whose directory name says nothing about the project. */
function repositoryWithWorktree(name: string, origin?: string) {
  const main = directory("repos", name);
  const worktree = join(home, "worktrees", `${name}-dev`, "clean-core");
  git(main, "init", "-q");
  git(main, "commit", "-q", "--allow-empty", "-m", "first");

  if (origin) git(main, "remote", "add", "origin", origin);

  git(main, "worktree", "add", "-q", "--detach", worktree);

  return { main, worktree };
}

test("a clone and its linked worktree share the origin name", async () => {
  const { main, worktree } = repositoryWithWorktree("Lamp_Checkout", "git@example.com:sol/The.Lantern.git");
  const projects = new ProjectFinder({}, home);

  expect(await projects.find(join(main, "not/created/yet"))).toBe("the-lantern");
  expect(await projects.find(join(worktree, "src"))).toBe("the-lantern");
});

test("without an origin each checkout uses its own basename", async () => {
  const { main, worktree } = repositoryWithWorktree("harbor");
  const projects = new ProjectFinder({}, home);
  expect(await projects.find(main)).toBe("harbor");
  expect(await projects.find(worktree)).toBe("clean-core");
});

test("a relative submodule pointer follows its origin unless a marker overrides it", async () => {
  const root = directory("site");
  writeFileSync(join(root, ".git"), "gitdir: ../modules/site\n");
  writeFileSync(join(directory("modules/site"), "config"), '[remote "origin"]\n url = https://example.org/team/Harbour.git\n');
  expect(await new ProjectFinder({}, home).find(root)).toBe("harbour");
  writeFileSync(join(root, ".athanor-project"), "lagoon");
  expect(await new ProjectFinder({}, home).find(root)).toBe("lagoon");
});

test("agent hints follow the nearest OMP directory, then the user profile, without merging definitions", async () => {
  const user = directory(".omp/agent");
  const cwd = directory("project/src");
  const agent = { kind: "sub", name: "lookout", id: "0-Watch", depth: 1 } as const;
  const profile = () => new AgentHints(user).get({ agent, cwd });
  const local = join(directory("project/.omp/agents"), "lookout.md");
  writeFileSync(join(directory(".omp/agent/agents"), "lookout.md"), "---\nspecialty: design\nstage: prove\n---");
  expect(await profile()).toEqual({ specialty: "design", stage: "prove" });

  writeFileSync(local, "---\nspecialty: 3d\nstage: [invalid]\n---");
  expect(await profile()).toEqual({ specialty: "3d", stage: undefined });
  writeFileSync(local, "---\nspecialty: [broken\n---");
  expect(await profile()).toEqual({ specialty: undefined, stage: undefined });
  writeFileSync(join(directory("project/.omp"), "outside.md"), "---\nstage: build\n---");
  expect(await new AgentHints(user).get({ cwd, agent: { ...agent, name: "../outside" } })).toBeUndefined();
});

test("a marker file names its subtree, and an invalid one leaves the repository name", async () => {
  const repository = directory("monorepo");
  directory("monorepo/.git");
  writeFileSync(join(directory("monorepo/reef"), ".athanor-project"), "coral\r\n");
  writeFileSync(join(directory("monorepo/shoal"), ".athanor-project"), "Not A Slug\n");
  const projects = new ProjectFinder({}, home);

  expect(await projects.find(join(repository, "reef/src"))).toBe("coral");
  expect(await projects.find(join(repository, "shoal/src"))).toBe("monorepo");
});

test("a home repository does not own loose directories, and ATHANOR_PROJECT overrides every directory", async () => {
  const dotfiles = directory("operator");
  directory("operator/.git");
  const notes = directory("operator/notes");

  expect(await new ProjectFinder({}, dotfiles).find(notes)).toBeUndefined();
  expect(await new ProjectFinder({ ATHANOR_PROJECT: "beacon" }, dotfiles).find(notes)).toBe("beacon");
  expect(await new ProjectFinder({ ATHANOR_PROJECT: "beacon" }, dotfiles).find(undefined)).toBe("beacon");
});

test("one lookup answers for the rest of the repository without reading it again", async () => {
  const repository = directory("cached");
  directory("cached/.git");
  const projects = new ProjectFinder({}, home);
  expect(await projects.find(join(repository, "src/deep"))).toBe("cached");

  rmSync(join(repository, ".git"), { recursive: true });

  expect(await projects.find(join(repository, "src/other"))).toBe("cached");
  expect(await new ProjectFinder({}, home).find(join(repository, "src/other"))).toBeUndefined();
});

test("a long session evicts stale directory answers", async () => {
  const root = directory("long-session");
  const projects = new ProjectFinder({}, home);
  expect(await projects.find(root)).toBeUndefined();
  writeFileSync(join(root, ".athanor-project"), "new-project");
  expect(await projects.find(root)).toBeUndefined();

  for (let i = 0; i < 1024; i++) await projects.find(join(home, `other-${i}`));

  expect(await projects.find(root)).toBe("new-project");
});

test("a start beyond the parent limit does not hide the repository from nearer starts", async () => {
  const repository = directory("tall");
  directory("tall/.git");
  const levels = Array.from({ length: 17 }, (_, level) => `l${level}`);
  const projects = new ProjectFinder({}, home);

  expect(await projects.find(join(repository, ...levels))).toBeUndefined();
  expect(await projects.find(join(repository, ...levels.slice(0, 16)))).toBe("tall");
});

test.each([
  ["cd '/a b'/c && ls", "/a b/c"],
  ["cd /a\\ b; ls", "/a b"],
  ["(cd ../reef && make)", "../reef"],
  ['cd "$HOME/reef"\nls', "~/reef"],
  ["GIT_PAGER=cat git --no-pager -C ~/reef log", "~/reef"],
  ["cd $REPO && ls", undefined],
  ["cd - && ls", undefined],
  ["diff -C 3 old new", undefined],
  ["echo cd /reef && ls", undefined],
  ["ssh tower 'cd /reef && ls'", undefined],
])("the leading directory of %s", (command, expected) => {
  expect(commandDirectory(command)).toBe(expected);
});
