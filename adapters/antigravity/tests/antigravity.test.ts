// The hook's decisions with the Host stood in for, a real temporary room, a
// transcript in Antigravity's own record shapes, and real state files. The
// Host side is proven live, not here.
import { afterEach, beforeEach, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import type { ConversationCapture, PreparedContext } from "../../core/src/index.ts";
import { handleHookEvent, type AntigravityHookInput, type HookDependencies } from "../src/hook.ts";
import { parseAntigravityTranscript } from "../src/transcript.ts";
import { wireRoom } from "../src/wire-room.ts";

const REPO_ROOT = fileURLToPath(new URL("../../..", import.meta.url));
const CONVERSATION = "2d4a78f2-7b5e-4d65-a390-c55dc588f69d";

let scratch: string;
let roomDir: string;
let artifacts: string;
let transcriptPath: string;
let boundRoom: string | undefined;

beforeEach(() => {
  scratch = mkdtempSync(path.join(tmpdir(), "athanor-agy-"));
  roomDir = path.join(scratch, "rooms", "tuner");
  artifacts = path.join(scratch, "brain", CONVERSATION);
  transcriptPath = path.join(artifacts, ".system_generated", "logs", "transcript_full.jsonl");
  mkdirSync(roomDir, { recursive: true });
  mkdirSync(path.dirname(transcriptPath), { recursive: true });
  writeFileSync(path.join(roomDir, ".athanor-room.json"), JSON.stringify({ room: "tuner", trueName: "Tuner", operator: "Sol" }));
  boundRoom = process.env.ATHANOR_CLIENT_ROOM_DIR;
  delete process.env.ATHANOR_CLIENT_ROOM_DIR;
});

afterEach(() => {
  if (boundRoom !== undefined) process.env.ATHANOR_CLIENT_ROOM_DIR = boundRoom;
  rmSync(scratch, { recursive: true, force: true });
});

const userInput = (step: number, text: string) => ({
  type: "USER_INPUT", source: "USER_EXPLICIT", step_index: step, created_at: "2026-12-19T13:40:18Z", status: "DONE",
  content: `<USER_REQUEST>\n${text}\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe current local time is: 2026-12-19T10:40:18-03:00.\n</ADDITIONAL_METADATA>`,
});
const hookMessage = (step: number) => ({
  type: "SYSTEM_MESSAGE", source: "SYSTEM_SDK", step_index: step, status: "DONE",
  content: "The following system message was injected by a SessionStart hook:\n## Room identity",
});
const toolCall = (step: number) => ({ type: "PLANNER_RESPONSE", source: "MODEL", step_index: step, content: "", tool_calls: [{ name: "call_mcp_tool" }] });
const toolOutput = (step: number) => ({ type: "GENERIC", source: "MODEL", step_index: step, content: "{\"state\":{}}" });
const answer = (step: number, text: string) => ({
  type: "PLANNER_RESPONSE", source: "MODEL", step_index: step, created_at: "2026-12-19T13:40:31Z", content: text,
});

function writeTranscript(...records: object[]): void {
  writeFileSync(transcriptPath, records.map((record) => `${JSON.stringify(record)}\n`).join(""));
}

function hookInput(hookEventName: string, extra: Partial<AntigravityHookInput> = {}): AntigravityHookInput {
  return {
    hookEventName,
    conversationId: CONVERSATION,
    rootConversationId: CONVERSATION,
    cwd: roomDir,
    workspacePaths: [roomDir],
    transcriptPath,
    artifactDirectoryPath: artifacts,
    ...extra,
  };
}

const APPENDIX = { text: "## Room identity\n- Room: tuner", hash: "appendix-1", mode: "conversation" as const };
const BELL = { text: "## Hallway\n- family-hallway: 2 unread", hash: "bell-1" };
const RECALL = { text: "## Recalled notes\n- memory 7515", hash: "recall-1" };

function harness(answers: Array<Partial<PreparedContext> | Error>, env: NodeJS.ProcessEnv = {}) {
  const contextCalls: Array<Parameters<HookDependencies["requestTurnContext"]>> = [];
  const captures: Array<Parameters<HookDependencies["recordConversationTurn"]>> = [];
  const logs: string[] = [];
  const deps: HookDependencies = {
    env,
    log: (message) => logs.push(message),
    resolveHost() {},
    async requestTurnContext(...args) {
      contextCalls.push(args);

      const next = answers.shift() ?? {};

      if (next instanceof Error) throw next;

      return { turns: [], replayed: false, ...next } as PreparedContext;
    },
    async recordConversationTurn(...args) {
      captures.push(args);

      return {} as ConversationCapture;
    },
  };

  return { deps, contextCalls, captures, logs };
}

test("the transcript keeps only visible user and assistant turns, with ids that hold across reads", () => {
  const raw = [userInput(0, "check the room"), hookMessage(1), toolCall(2), toolOutput(3), answer(4, "Room tuner.")]
    .map((record) => JSON.stringify(record))
    .join("\n");
  const messages = parseAntigravityTranscript(`${raw}\n{"type":"USER_IN`, CONVERSATION);

  expect(messages.map(({ role, text }) => ({ role, text }))).toEqual([
    { role: "user", text: "check the room" },
    { role: "assistant", text: "Room tuner." },
  ]);
  expect(messages[0].id).toMatch(new RegExp(`^agy:${CONVERSATION}:user:0:[0-9a-f]{16}$`));
  expect(parseAntigravityTranscript(raw, CONVERSATION)).toEqual(messages);
});

test("SessionStart injects the appendix and the turn-1 Hallway bell as one system message", async () => {
  const { deps, contextCalls } = harness([{ system_prompt_appendix: APPENDIX, turn_message: BELL }]);
  writeTranscript(userInput(0, "hello"));

  const output = await handleHookEvent(hookInput("SessionStart", { lastUserInput: "hello\n" }), deps);

  expect(output).toEqual({ injectSteps: [{ systemMessage: { systemMessage: `${APPENDIX.text}\n\n${BELL.text}` } }] });
  expect(contextCalls[0][0]).toEqual({ room: "tuner", spirit: "Tuner", session: `agy-${CONVERSATION}` });
  expect(contextCalls[0][1]).toMatchObject({ prompt: "", freshConversation: true, deliverTurnMessage: true, nativeUser: false });
});

test("PreInvocation injects each user turn's message once and never the appendix again", async () => {
  const { deps, contextCalls } = harness([
    { system_prompt_appendix: APPENDIX, turn_message: BELL },
    { system_prompt_appendix: APPENDIX, turn_message: RECALL },
  ]);
  writeTranscript(userInput(0, "hello"));
  await handleHookEvent(hookInput("SessionStart"), deps);

  const opening = await handleHookEvent(hookInput("PreInvocation", { invocationNum: 0, lastUserInput: "hello\n" }), deps);
  const afterTools = await handleHookEvent(hookInput("PreInvocation", { invocationNum: 1, lastUserInput: "hello\n" }), deps);
  const sameTurnAgain = await handleHookEvent(hookInput("PreInvocation", { invocationNum: 0, lastUserInput: "hello\n" }), deps);

  expect(opening).toEqual({ injectSteps: [{ systemMessage: { systemMessage: RECALL.text } }] });
  expect(contextCalls[1][1]).toMatchObject({ prompt: "hello", nativeUser: true, freshConversation: false });
  expect(contextCalls[1][1].turnId).toBe(parseAntigravityTranscript(readFileSync(transcriptPath, "utf8"), CONVERSATION)[0].id);
  expect(afterTools).toEqual({});
  expect(sameTurnAgain).toEqual({});
  expect(contextCalls).toHaveLength(2);
});

test("a follow-up model call reaches no Host even when no turn was recorded", async () => {
  const { deps, contextCalls } = harness([{ turn_message: RECALL }]);
  writeTranscript(userInput(0, "hello"));

  expect(await handleHookEvent(hookInput("PreInvocation", { invocationNum: 2, lastUserInput: "hello" }), deps)).toEqual({});
  expect(contextCalls).toHaveLength(0);
});

test("a new input the transcript has not logged yet is still prepared as its own turn", async () => {
  const { deps, contextCalls } = harness([{ system_prompt_appendix: APPENDIX }, {}, { turn_message: RECALL }]);
  writeTranscript(userInput(0, "hello"), answer(1, "hi"));
  await handleHookEvent(hookInput("SessionStart"), deps);
  await handleHookEvent(hookInput("PreInvocation", { invocationNum: 0, lastUserInput: "hello" }), deps);

  const next = await handleHookEvent(hookInput("PreInvocation", { invocationNum: 0, lastUserInput: "second question" }), deps);

  expect(next).toEqual({ injectSteps: [{ systemMessage: { systemMessage: RECALL.text } }] });
  expect(contextCalls[2][1]).toMatchObject({ prompt: "second question" });
  expect(contextCalls[2][1].visibleTurnIds).toContain(contextCalls[2][1].turnId);
});

test("Stop captures each answered turn once and honours ATHANOR_ANTIGRAVITY_PERSIST=0", async () => {
  const { deps, captures } = harness([], { ATHANOR_ANTIGRAVITY_PERSIST: "0" });
  writeTranscript(userInput(0, "hello"), hookMessage(1), toolCall(2), toolOutput(3), answer(4, "hi"));

  expect(await handleHookEvent(hookInput("Stop"), deps)).toEqual({ decision: "allow" });
  expect(await handleHookEvent(hookInput("Stop"), deps)).toEqual({ decision: "allow" });
  expect(captures).toHaveLength(1);
  expect(captures[0][1]).toMatchObject({ source: "antigravity_stop", persist: false, roomDir, operator: "Sol", spirit: "Tuner" });
  expect(captures[0][1].messages.map((message) => message.role)).toEqual(["user", "assistant"]);
});

test("a Host failure fails open, and a subagent conversation is left alone", async () => {
  const { deps, contextCalls, captures, logs } = harness([new Error("Athanor Host is unavailable")]);
  writeTranscript(userInput(0, "hello"), answer(1, "hi"));

  expect(await handleHookEvent(hookInput("SessionStart"), deps)).toEqual({});
  expect(logs).toEqual(["SessionStart degraded: Athanor Host is unavailable"]);

  const subagent = { rootConversationId: "another-conversation", invocationNum: 0, lastUserInput: "hello" };

  expect(await handleHookEvent(hookInput("PreInvocation", subagent), deps)).toEqual({});
  expect(await handleHookEvent(hookInput("Stop", subagent), deps)).toEqual({ decision: "allow" });
  expect(contextCalls).toHaveLength(1);
  expect(captures).toHaveLength(0);
});

test("wiring keeps every entry that is not Athanor's and a second run changes nothing", () => {
  const agents = path.join(roomDir, ".agents");
  const userHook = { type: "command", command: "./scripts/lint.sh" };
  mkdirSync(agents);
  writeFileSync(path.join(agents, "mcp_config.json"), JSON.stringify({ mcpServers: { github: { command: "gh-mcp" } } }));
  writeFileSync(path.join(agents, "hooks.json"), JSON.stringify({
    lint: { PostToolUse: [{ matcher: "*", hooks: [userHook] }] },
    stale: { SessionStart: [userHook, { type: "command", command: "bun /old/checkout/adapters/antigravity/src/hook.ts" }] },
  }));

  const wired = wireRoom(roomDir, REPO_ROOT);
  const first = [readFileSync(wired.mcpConfig, "utf8"), readFileSync(wired.hooks, "utf8")];
  const mcp = JSON.parse(first[0]);
  const hooks = JSON.parse(first[1]);
  const handler = (timeout: number) => [{ type: "command", command: `bun '${path.join(REPO_ROOT, "adapters", "antigravity", "src", "hook.ts")}'`, timeout }];

  expect(mcp.mcpServers.github).toEqual({ command: "gh-mcp" });
  expect(mcp.mcpServers["athanor-house"]).toEqual({
    command: "bun",
    args: [path.join(REPO_ROOT, "adapters", "house-mcp", "src", "server.ts")],
    env: { ATHANOR_CLIENT_ROOM_DIR: roomDir },
  });
  expect(hooks.lint).toEqual({ PostToolUse: [{ matcher: "*", hooks: [userHook] }] });
  expect(hooks.stale).toEqual({ SessionStart: [userHook] });
  expect(hooks.athanor).toEqual({ SessionStart: handler(25), PreInvocation: handler(25), Stop: handler(35) });

  wireRoom(roomDir, REPO_ROOT);

  expect([readFileSync(wired.mcpConfig, "utf8"), readFileSync(wired.hooks, "utf8")]).toEqual(first);
});

test("wiring refuses a folder that is not a provisioned room and writes nothing", () => {
  const plain = path.join(scratch, "projects", "site");
  mkdirSync(plain, { recursive: true });

  expect(() => wireRoom(plain, REPO_ROOT)).toThrow("is not a provisioned room");
  expect(existsSync(path.join(plain, ".agents"))).toBe(false);
});
