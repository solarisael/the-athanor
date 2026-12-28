import { afterAll, beforeAll, expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join, resolve } from "node:path";

const hook = resolve(import.meta.dir, "../src/hook.ts");

let root: string;
let repo: string;

beforeAll(() => {
  root = realpathSync(mkdtempSync(join(tmpdir(), "agy-gate-")));
  repo = join(root, "repo");
  mkdirSync(repo);
  execFileSync("git", ["init", "-q"], { cwd: repo });
});
afterAll(() => rmSync(root, { recursive: true, force: true }));

function answer(code: number, card: string) {
  writeFileSync(join(root, "athanor"), `#!/bin/sh\nprintf '%s' '${card}'\nexit ${code}\n`);
  chmodSync(join(root, "athanor"), 0o755);
}

/** Runs without a House, because proof warnings must not depend on it. */
async function run(event: Record<string, unknown>) {
  const child = Bun.spawn([process.execPath, "--no-env-file", hook], {
    cwd: repo, env: { PATH: `${root}${delimiter}${process.env.PATH}`, HOME: root },
    stdin: new Blob([JSON.stringify({ conversationId: "root", ...event })]), stdout: "pipe", stderr: "pipe",
  });
  const [stdout, stderr] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text()]);

  return { reply: JSON.parse(stdout), stderr };
}

test("Stop warns about unproved edits and the next turn tells the model", async () => {
  const stop = { hookEventName: "Stop", workspacePaths: [repo], cwd: repo };
  answer(0, "clean tree");
  expect((await run(stop)).stderr).not.toContain("UNVERIFIED");

  execFileSync("git", ["config", "status.showUntrackedFiles", "no"], { cwd: repo });
  writeFileSync(join(repo, "new.ts"), "1");
  answer(1, "tests missing");
  const warned = await run(stop);
  expect(warned.reply).toEqual({ decision: "allow" });
  expect(warned.stderr.split("UNVERIFIED EDITS")).toHaveLength(2);
  expect(warned.stderr).toContain(`${repo}\ntests missing`);
  expect((await run({ hookEventName: "Stop" })).stderr).toContain(`${repo}\ntests missing`);

  const next = { ...stop, hookEventName: "PreInvocation" };
  expect((await run(next)).reply.injectSteps[0].systemMessage.systemMessage).toContain("tests missing");
  expect((await run({ ...next, invocationNum: 1 })).reply).toEqual({});

  answer(0, "all green");
  expect((await run(stop)).stderr).not.toContain("UNVERIFIED");
  expect((await run(next)).reply).toEqual({});

  answer(1, "tests missing");
  expect((await run({ hookEventName: "Stop", cwd: root })).stderr).not.toContain("UNVERIFIED");
});
