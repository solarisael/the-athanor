import { afterAll, beforeAll, beforeEach, describe, expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import type { ExtensionAPI } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import { refusal, registerGate } from "../gate.ts";

const path = process.env.PATH;
const bypass = process.env.ATHANOR_GATE_BYPASS;

let root: string;
let bin: string;
let repo: string;
let other: string;
let plain: string;

function git(directory: string, ...args: string[]) {
  return execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@t", ...args], { cwd: directory, encoding: "utf8" });
}

function program(name: string, body: string) {
  writeFileSync(join(bin, name), `#!/bin/sh\n${body}\n`);
  chmodSync(join(bin, name), 0o755);
}

/** The gate CLI answers with this card and records each question. */
function answer(code: number, card = "", detail = "") {
  program("athanor", `echo "$PWD|$*|bypass=$ATHANOR_GATE_BYPASS" >> '${root}/asked'
printf '%s' '${card}'
printf '%s' '${detail}' >&2
exit ${code}`);
}

function asked(): string[] {
  const file = join(root, "asked");

  return existsSync(file) ? readFileSync(file, "utf8").trim().split("\n") : [];
}

const bash = (command: string, cwd = repo) => refusal({ toolName: "bash", input: { command } }, cwd);
const staged = (directory = repo) => `${directory}|gate check --staged|bypass=`;
const head = (directory = repo) => `${directory}|gate check --tree HEAD|bypass=`;

beforeAll(() => {
  root = realpathSync(mkdtempSync(join(tmpdir(), "omp-gate-")));
  bin = join(root, "bin");
  repo = join(root, "repo");
  other = join(root, "other repo's");
  plain = join(root, "plain");
  for (const directory of [bin, repo, other, plain]) mkdirSync(directory);
  for (const directory of [repo, other]) {
    git(directory, "init", "-q", "-b", "main");
    git(directory, "commit", "-q", "--allow-empty", "-m", "first");
    git(directory, "branch", "old");
    git(directory, "commit", "-q", "--allow-empty", "-m", "second");
  }
  // Runs the remote command here, through a shell, as sshd does.
  program("ssh", `for last; do :; done; echo "$*" >> '${root}/dialled'; HOME='${root}' exec sh -c "$last"`);
  process.env.PATH = `${bin}${delimiter}${path}`;
  process.env.ATHANOR_GATE_BYPASS = "1";
});
beforeEach(() => {
  rmSync(join(root, "asked"), { force: true });
  rmSync(join(root, "dialled"), { force: true });
  answer(0, "tree abc ✓");
});
afterAll(() => {
  process.env.PATH = path;
  if (bypass === undefined) delete process.env.ATHANOR_GATE_BYPASS;
  else process.env.ATHANOR_GATE_BYPASS = bypass;
  rmSync(root, { recursive: true, force: true });
});

describe("a commit or push asks the gate about its own repository, without an inherited bypass", () => {
  const cases: [command: string, question: () => string][] = [
    ["git commit -m 'ship it'", staged],
    ["cargo fmt && git status && git commit --amend --no-edit", staged],
    ["git commit -m \"$(cat <<'EOF'\nDon't run git push -n --no-verify; (it's text\nEOF\n)\"", staged],
    ["git commit -F - <<EOF\nmessage --no-verify\nEOF", staged],
    ["timeout 60 git commit -m 'mentions --no-verify'", staged],
    ["bash -lc 'git commit -m x'", staged],
    ["FOO=1 if true; then git commit -m x; fi", staged],
    ["git push", head],
    ["git push -n origin main", head],
    ["git push -u origin HEAD:refs/heads/review", head],
  ];

  test.each(cases)("%s", async (command, question) => {
    expect(await bash(command)).toBeUndefined();
    expect(asked()).toEqual([question()]);
  });

  test("through cd, git -C and a subshell that ends", async () => {
    for (const command of [
      `cd "${other}" && git commit -m x`,
      `git -C '../other repo'\\''s' commit -m x`,
      `(cd /tmp); cd "${other}"; git commit -m x`,
    ]) {
      rmSync(join(root, "asked"), { force: true });
      expect(await bash(command)).toBeUndefined();
      expect(asked()).toEqual([staged(other)]);
    }
    rmSync(join(root, "asked"), { force: true });
    await bash(`(cd "${other}" && git status); git commit -m x`);
    expect(asked()).toEqual([staged()]);
  });
});

test("a failed gate blocks with its card, and no answer blocks too", async () => {
  answer(1, "tree abc · tests ✗", "missing: tests");
  expect(await bash("git commit -m x")).toBe("tree abc · tests ✗\n\nmissing: tests");
  expect(await bash("git push")).toStartWith("tree abc · tests ✗");

  answer(2, "", "error: unrecognized subcommand");
  expect(await bash("git commit -m x")).toMatch(/gate unavailable.*unrecognized subcommand/i);

  rmSync(join(bin, "athanor"));
  process.env.PATH = `${bin}${delimiter}/usr/bin${delimiter}/bin${delimiter}/run/current-system/sw/bin`;
  try {
    expect(await bash("git commit -m x")).toMatch(/gate unavailable/i);
  } finally {
    process.env.PATH = `${bin}${delimiter}${path}`;
  }
  expect(await bash(`cd '${root}/missing' && git commit -m x`)).toMatch(/gate unavailable/i);
});

test.each([
  "git commit --no-verify -m x",
  "git commit --no-verif -m x",
  "git commit -nm x",
  "git commit -qanm x",
  "git push --no-verify",
  "git merge --no-verify topic",
  "git -c core.hooksPath=/dev/null commit -m x",
  "ATHANOR_GATE_BYPASS=1 git commit -m x",
  "env ATHANOR_GATE_BYPASS=1 git commit -m x",
  "export ATHANOR_GATE_BYPASS=1",
  "ATHANOR_GATE_BYPASS=1; export ATHANOR_GATE_BYPASS",
  "echo $(git commit -nm x)",
  "bash <<'EOF'\ngit commit -nm x\nEOF",
  "echo $((1<<2))\ngit commit -nm x",
  "ssh tower 'cd repo && git commit -nm x'",
])("an agent cannot bypass the gate: %s", async command => {
  expect(await bash(command)).toMatch(/only the operator can bypass/);
  expect(asked()).toEqual([]);
});

test("eval code cannot turn the hook off", async () => {
  const code = (text: string) => refusal({ toolName: "eval", input: { code: text } }, repo);

  expect(await code(`os.environ["ATHANOR_GATE_BYPASS"] = "1"`)).toMatch(/only the operator/);
  expect(await code(`sh("git commit --no-verify -m x")`)).toMatch(/only the operator/);
  expect(await code(`print(os.environ["ATHANOR_GATE_BYPASS"] == "1")`)).toBeUndefined();
});

test.each([
  ["git add -A && git commit -m x", /earlier git command/],
  ["git commit -m x && git push", /earlier git command/],
  ["git commit -am x", /staged tree/],
  ["git commit -m x --only a.ts", /staged tree/],
  ["git commit -m x a.ts", /staged tree/],
  ["git commit $FLAGS", /cannot tell/],
  ["git $VERB -m x", /cannot tell/],
  ["cd $DIR && git commit -m x", /cannot tell/],
  ["cd a || cd b; git commit -m x", /cannot tell/],
  ["GIT_INDEX_FILE=/tmp/i git commit -m x", /cannot tell/],
  ["git --git-dir=/tmp/x commit -m x", /cannot tell/],
  ["git commit -m 'open", /cannot tell/],
  ["git push origin old", /not the checked-out commit/],
  ["git push --all", /other branches/],
  ["git push --tags", /other branches/],
  ["ssh -p 22 tower 'cd repo && git commit -m x'", /cannot check this remote/],
  ["ssh -o ProxyCommand=x tower 'git push'", /cannot check this remote/],
  ["ssh tower 'ssh inner git push'", /cannot check this remote/],
])("a commit that the gate cannot check is refused: %s", async (command, reason) => {
  expect(await bash(command)).toMatch(reason);
  expect(asked()).toEqual([]);
});

test.each(["remote.origin.mirror", "push.followTags"])("extra refs from %s cannot use HEAD proof", async setting => {
  git(other, "config", setting, "true");
  try {
    expect(await bash("git push origin", other)).toContain("other than HEAD");
    expect(asked()).toEqual([]);
    git(other, "config", setting, "false");
    expect(await bash("git push origin", other)).toBeUndefined();
    expect(asked()).toEqual([head(other)]);
  } finally {
    git(other, "config", "--unset", setting);
  }
});

test("custom push defaults need an explicit source", async () => {
  git(other, "config", "remote.origin.push", "refs/heads/old");
  try {
    expect(await bash("git push origin", other)).toContain("explicit HEAD");
    expect(await bash("git push origin HEAD", other)).toBeUndefined();
    expect(asked()).toEqual([head(other)]);
  } finally {
    git(other, "config", "--unset", "remote.origin.push");
  }
});

test("other commands and directories outside a repository are left alone", async () => {
  answer(1, "red");
  for (const command of [
    "git status", "git log --grep push", "echo 'git push' git push", "rg ATHANOR_GATE_BYPASS=1", "git push origin :gone",
    "git push --delete origin gone", "git stash push -m x", "gh issue create --title 'git commit --no-verify'",
    "unset ATHANOR_GATE_BYPASS", `cd '${plain}' && git commit -m x`, "ssh tower uptime",
  ]) expect(await bash(command)).toBeUndefined();
  expect(asked()).toEqual([]);
});

test("a remote commit asks that host's gate in the same directory", async () => {
  for (const command of [
    `ssh tower "cd '${other.replace("'", "'\\''")}' && git commit -m x"`,
    `ssh -T -o BatchMode=yes me@tower bash -s <<'EOF'\ncd "$HOME/other repo's"\ngit commit -m x\nEOF`,
    `cd "ssh://tower${other}" && git commit -m x`,
  ]) {
    rmSync(join(root, "asked"), { force: true });
    expect(await bash(command, plain)).toBeUndefined();
    expect(asked()).toEqual([staged(other)]);
  }
  expect(readFileSync(join(root, "dialled"), "utf8")).toContain("BatchMode=yes");

  answer(1, "remote red");
  expect(await bash("ssh tower 'cd ~/repo && git push'", plain)).toBe("remote red");
  expect(await bash("ssh tower 'cd ~/gone && git push'", plain)).toMatch(/gate unavailable in tower:/i);
});

/** Only the hooks that the gate uses. */
function session(cwd: string) {
  const handlers = new Map<string, (event: unknown, ctx: unknown) => unknown>();
  const notices: string[] = [];
  const ctx = {
    cwd, sessionManager: { getSessionId: () => "one" }, ui: { notify: (text: string) => { notices.push(text); } },
  };
  registerGate({ on: (name: string, handler: (event: unknown, ctx: unknown) => unknown) => handlers.set(name, handler) } as unknown as ExtensionAPI);
  const emit = async (name: string, event: object, id = "one") =>
    handlers.get(name)?.(event, { ...ctx, sessionManager: { getSessionId: () => id } });

  return {
    notices, emit,
    end: (willContinue = false) => emit("agent_end", { willContinue }),
    context: async () => JSON.stringify(await emit("context", { messages: [] }) ?? null),
  };
}

const cell = (code: string) => ({ toolName: "eval", input: { code } });
const submit = `await d.commit("ship")`;
const installed = "#!/bin/sh\nexec athanor gate check --staged\n";

test.each([
  `await d.commit("ship", no_verify=True)`,
  `await d.commit("ship", no_verify=flag)`,
  `await d.commit("ship", no_verify=False or True)`,
  `await d.commit("ship", { noVerify: true })`,
  `await d.commit("ship", { "noVerify": 0.1 })`,
  `options = {"no_verify": 1}`,
  `env = {"ATHANOR_GATE_BYPASS": "1"}`,
  `subprocess.run(["git", "-c", "core.hooksPath=/dev/null", "commit"])`,
  `subprocess.run(["git",\n "commit",\n "--no-verify"])`,
  `subprocess.run(["git",\n "commit",\n "-n"])`,
  `subprocess.run(["git",\n "push",\n "--no-veri"])`,
])("eval refuses bypass: %s", async code => {
  expect(await refusal(cell(code), plain)).toContain("only the operator");
});

test.each([`sh("git push")`, `run(["git", "-C", root,\n "push", "origin", "HEAD"])`])(
  "eval routes pushes to bash: %s", async code => {
    expect(await refusal(cell(code), plain)).toMatch(/bash.*HEAD.*refspec/);
  },
);

describe("the private draft index needs the repository's own hook", () => {
  let gated: string;
  let hook: string;

  beforeEach(() => {
    gated = mkdtempSync(join(root, "draft repo-"));
    git(gated, "init", "-q");
    git(gated, "commit", "-q", "--allow-empty", "-m", "base");

    hook = join(gated, ".git/hooks/pre-commit");
    writeFileSync(join(gated, ".athanor-proof.toml"), "");
  });

  test("only commit requires the executable staged check, not inspection", async () => {
    const { emit } = session(gated);
    const run = (code: string) => emit("tool_call", cell(code));

    expect(await run("d = await commit.draft(); await d.show(); await d.diff()")).toBeUndefined();
    expect(await run(submit)).toMatchObject({ block: true, reason: expect.stringContaining("athanor gate install-hook") });
    expect(await run(`sh("git commit -m ship")`)).toMatchObject({ block: true });

    writeFileSync(hook, installed, { mode: 0o644 });
    expect(await run(submit)).toMatchObject({ block: true });

    chmodSync(hook, 0o755);
    writeFileSync(hook, "#!/bin/sh\n# exec athanor gate check --staged\nexit 0\n");
    expect(await run(submit)).toMatchObject({ block: true });

    writeFileSync(hook, installed);
    for (const value of ["False", "None", "0"]) {
      expect(await run(`await d.commit("ship", no_verify=${value})`)).toBeUndefined();
    }

    for (const value of ["false", "null", "undefined", "0"]) {
      expect(await run(`await d.commit("ship", { noVerify: ${value} })`)).toBeUndefined();
    }
  });

  test.each([`sh("ssh tower git commit -m hi")`, `sh("git -C ssh://tower/repo commit")`])(
    "routes remote commits to bash: %s", async code => {
      expect(await refusal(cell(code), plain)).toMatch(/bash.*remote host/);
    },
  );

  test("interleaved options still check the target and route pushes", async () => {
    const command = `git --no-pager -C '${gated}' --no-optional-locks`;

    expect(await refusal(cell(`sh("${command} commit -m hi")`), plain)).toContain(gated);
    expect(await refusal(cell(`sh("${command} push")`), plain)).toMatch(/bash.*HEAD/);
  });

  test("remote work and eval literals never dial SSH for local drafts", async () => {
    const { emit, end } = session(repo);
    const path = `ssh://tower${gated}/a.ts`;
    await emit("tool_result", { toolName: "write", input: { path, content: "1" } });

    await end();
    rmSync(join(root, "dialled"), { force: true });

    await emit("tool_call", cell(`remote = "ssh://tower${gated}"`));
    expect(await emit("tool_call", cell(submit))).toBeUndefined();
    expect(existsSync(join(root, "dialled"))).toBe(false);
  });

  test.each(["work", "draft", "variable"])("remembers %s across turns outside cwd", async source => {
    const { emit, end } = session(plain);
    const run = (code: string) => emit("tool_call", cell(code));

    if (source === "work") {
      const path = join(gated, "a.ts");
      await emit("tool_result", { toolName: "write", input: { path, content: "1" } });
    } else if (source === "variable") {
      await run(`root = '${gated}'`);
      await run("d = await commit.draft(repo=root)");
    } else {
      await run(`const d = await commit.draft({ repo: "${gated}" })`);
    }

    await end();
    expect(await run(submit)).toMatchObject({ block: true, reason: expect.stringContaining(gated) });
    expect(await emit("tool_call", cell(submit), "two")).toBeUndefined();

    writeFileSync(hook, installed, { mode: 0o755 });
    expect(await run(submit)).toBeUndefined();
  });

  test("linked worktrees follow shared hooks and core.hooksPath changes", async () => {
    const linked = join(root, "linked");
    git(gated, "worktree", "add", "-q", "--detach", linked);
    writeFileSync(join(linked, ".athanor-proof.toml"), "");

    expect(await refusal(cell(submit), linked)).toContain("install-hook");
    writeFileSync(hook, installed, { mode: 0o755 });
    expect(await refusal(cell(submit), linked)).toBeUndefined();

    git(gated, "config", "core.hooksPath", "custom");
    expect(await refusal(cell(submit), linked)).toContain("install-hook");
    expect(await refusal(cell(submit), repo)).toBeUndefined();
  });
});

describe("turn end", () => {
  afterAll(() => rmSync(join(repo, "new.ts"), { force: true }));

  test("warns the operator and the next request while a dirty tree has no proof", async () => {
    const { notices, end, context, emit } = session(repo);
    await end();
    await emit("tool_result", { toolName: "read", input: { path: "new.ts" } });
    await emit("tool_result", { toolName: "bash", input: { command: "git status" } });
    await emit("tool_result", { toolName: "bash", input: { command: "git branch --show-current" } });
    await end();
    expect(asked()).toEqual([]);
    await emit("tool_result", { toolName: "bash", input: { command: "touch new.ts" } });

    writeFileSync(join(repo, "new.ts"), "1");
    answer(1, "tree abc · tests ✗");
    await end(true);
    expect(notices).toEqual([]);

    await end();
    expect(notices).toEqual([expect.stringContaining(`UNVERIFIED EDITS in ${repo}\ntree abc · tests ✗`)]);
    expect(asked()).toEqual([`${repo}|gate status --worktree|bypass=`]);
    expect(await context()).toContain("tree abc · tests ✗");
    expect(await context()).toBe("null");

    await end();
    expect(notices).toHaveLength(1);
    answer(0, "tree abc ✓");
    await emit("tool_result", { toolName: "write", input: { path: "new.ts" } });
    await end();
    expect(notices).toHaveLength(1);
  });

  test("covers repositories the agent edited elsewhere, and stays quiet outside one", async () => {
    writeFileSync(join(repo, "new.ts"), "1");
    answer(1, "red");
    const { notices, end, emit } = session(plain);
    await end();
    expect(notices).toEqual([]);

    await emit("tool_result", { toolName: "write", input: { path: join(repo, "new.ts"), content: "1" }, isError: false });
    await end();
    expect(notices).toEqual([expect.stringContaining(`in ${repo}\n`)]);

    const absolute = session(plain);
    await absolute.emit("tool_result", { toolName: "bash", input: { command: `touch ${repo}/new.ts` }, isError: false });
    await absolute.end();
    expect(absolute.notices).toEqual([expect.stringContaining(`in ${repo}\n`)]);

    const remote = session(plain);
    await remote.emit("tool_result", { toolName: "bash", input: { command: "ssh tower 'cd ~/repo && touch new.ts'" }, isError: false });
    await remote.emit("tool_result", { toolName: "write", input: { path: `ssh://tower${repo}/new.ts`, content: "1" }, isError: false });
    await remote.end();
    expect(remote.notices).toEqual([expect.stringContaining(`in tower:${repo}\n`)]);
  });

  test("state roots and nested marked rooms are not code watches", async () => {
    const old = process.env.ATHANOR_STATE_DIR;
    const marker = join(repo, ".athanor-room.json");
    mkdirSync(join(repo, "nested"), { recursive: true });
    const watch = async () => {
      const s = session(repo);
      await s.emit("tool_result", { toolName: "write", input: { path: join(repo, "nested/file.ts") } });
      await s.end();
    };
    try {
      process.env.ATHANOR_STATE_DIR = repo;
      await watch();
      process.env.ATHANOR_STATE_DIR = plain;
      writeFileSync(marker, "{}");
      await watch();
      expect(asked()).toEqual([]);
      rmSync(marker);
      await watch();
      expect(asked()).toEqual([`${repo}|gate status --worktree|bypass=`]);
    } finally {
      rmSync(marker, { force: true });
      if (old === undefined) delete process.env.ATHANOR_STATE_DIR;
      else process.env.ATHANOR_STATE_DIR = old;
    }
  });

  test("reports a missing gate once", async () => {
    answer(2);
    const { notices, end, emit } = session(repo);
    await emit("tool_result", { toolName: "bash", input: { command: "touch new.ts" } });
    await end();
    await end();
    expect(notices).toEqual([expect.stringMatching(/gate unavailable/i)]);
  });

  test("ignores vanished temp worktrees and non-editing git worktree commands", async () => {
    const temp = join(plain, "vanished-wt");
    git(repo, "worktree", "add", "-q", "--detach", temp);
    answer(1, "red");
    const { notices, end, emit } = session(plain);

    await emit("tool_result", { toolName: "bash", input: { command: `git -C ${repo} worktree list` }, isError: false });
    await emit("tool_result", { toolName: "write", input: { path: join(temp, "sub/a.ts") }, isError: false });
    git(repo, "worktree", "remove", "--force", temp);

    await end();
    expect(notices).toEqual([]);
    expect(asked()).toEqual([]);
  });
});
