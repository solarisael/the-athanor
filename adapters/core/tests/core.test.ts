// Core contracts that need no Host: context formatting, atomic state files,
// and the Host-key refusals that house-mcp's suite does not reach.
import { afterEach, beforeEach, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import {
  formatPresenceContext,
  readJsonState,
  resolveHostEnvironment,
  StartupRefusal,
  writeJsonStateAtomic,
} from "../src/index.ts";

let scratch: string;

beforeEach(() => {
  scratch = mkdtempSync(path.join(tmpdir(), "athanor-core-"));
});

afterEach(() => {
  rmSync(scratch, { recursive: true, force: true });
});

const prepared = {
  system_prompt_appendix: { text: "## Room identity\n- Room: tuner\n", hash: "appendix-1", mode: "conversation" as const },
  turn_message: { text: "## Hallway\n- family-hallway: 2 unread", hash: "turn-1" },
};

test("session start carries the appendix and the turn message that holds the Hallway bell", () => {
  expect(formatPresenceContext(prepared, { includeAppendix: true })).toBe(
    "## Room identity\n- Room: tuner\n\n## Hallway\n- family-hallway: 2 unread",
  );
});

test("a turn carries only its turn message, never the appendix", () => {
  expect(formatPresenceContext(prepared)).toBe("## Hallway\n- family-hallway: 2 unread");
  expect(formatPresenceContext(prepared, { includeAppendix: false })).not.toContain("Room identity");
});

test("empty parts leave no separator behind", () => {
  const blankTurn = { ...prepared, turn_message: { text: "  \n", hash: "blank" } };

  expect(formatPresenceContext(blankTurn, { includeAppendix: true })).toBe("## Room identity\n- Room: tuner");
  expect(formatPresenceContext({ system_prompt_appendix: null, turn_message: null }, { includeAppendix: true })).toBe("");
  expect(formatPresenceContext(prepared, { includeAppendix: true, includeTurnMessage: false })).toBe("## Room identity\n- Room: tuner");
});

test("a state file round-trips through an atomic write and leaves no temporary file", () => {
  const file = path.join(scratch, "nested", "state.json");

  writeJsonStateAtomic(file, { lastTurnId: "one", appendixHash: null });
  writeJsonStateAtomic(file, { lastTurnId: "two", appendixHash: "a" });

  expect(readJsonState(file)).toEqual({ lastTurnId: "two", appendixHash: "a" });
  expect(readdirSync(path.dirname(file))).toEqual(["state.json"]);

  if (process.platform !== "win32") {
    expect(statSync(file).mode & 0o777).toBe(0o600);
    expect(statSync(path.dirname(file)).mode & 0o777).toBe(0o700);
  }
});

test("a missing or empty state file is no state, and a broken one is refused by name", () => {
  const file = path.join(scratch, "state.json");

  expect(readJsonState(file)).toBeUndefined();

  writeFileSync(file, "\n");
  expect(readJsonState(file)).toBeUndefined();

  writeFileSync(file, "{\"lastTurnId\":");
  expect(() => readJsonState(file)).toThrow(`${file} is not valid JSON`);

  writeFileSync(file, "[1]");
  expect(() => readJsonState(file)).toThrow(`${file} does not hold a JSON object`);
});

function refusal(env: NodeJS.ProcessEnv): string {
  try {
    resolveHostEnvironment(env, scratch);
  } catch (error) {
    if (error instanceof StartupRefusal) return error.message;

    throw error;
  }

  throw new Error("resolveHostEnvironment did not refuse");
}

test("a blank environment value counts as unset, so the data root fills it", () => {
  const dataRoot = path.join(scratch, ".local", "state", "athanor");

  mkdirSync(path.join(dataRoot, "config"), { recursive: true });
  writeFileSync(path.join(dataRoot, "host.token"), "root-token\n");
  writeFileSync(path.join(dataRoot, "config", "runtime.json"), JSON.stringify({ hostPort: 7010, houseId: "root-house" }));

  const env: NodeJS.ProcessEnv = { ATHANOR_HOST_TOKEN: "  ", ATHANOR_HOST_HOUSE_ID: "env-house" };
  const result = resolveHostEnvironment(env, scratch);

  expect(result.set.sort()).toEqual(["ATHANOR_HOST_TOKEN", "ATHANOR_HOST_URL"]);
  expect(env).toEqual({ ATHANOR_HOST_TOKEN: "root-token", ATHANOR_HOST_HOUSE_ID: "env-house", ATHANOR_HOST_URL: "ws://127.0.0.1:7010" });
});

test("a malformed client projection or data root stops the start with the file named", () => {
  const clientFile = path.join(scratch, ".omp", "agent", "athanor", "client.json");
  const configFile = path.join(scratch, ".local", "state", "athanor", "config", "runtime.json");

  mkdirSync(path.dirname(configFile), { recursive: true });
  writeFileSync(configFile, JSON.stringify({ hostPort: 70_000, houseId: "root-house" }));
  expect(refusal({})).toBe(`${configFile} has an invalid hostPort`);

  mkdirSync(path.dirname(clientFile), { recursive: true });
  writeFileSync(clientFile, JSON.stringify({ format: 1, hostToken: "t", houseId: "h" }));
  expect(refusal({})).toBe(`the client projection ${clientFile} has an unsupported format`);

  writeFileSync(clientFile, "{");
  expect(refusal({})).toStartWith(`${clientFile} is not valid JSON`);
});
