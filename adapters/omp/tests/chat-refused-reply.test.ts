// #93: a finished chat reply the Host refuses for good is retired once and the
// doorman takes the next say; a transport failure or a refusal that can clear
// retries the same report. The fake Host keeps a real ring: native chatNext
// hands the oldest unanswered say, so a retired say stays oldest.

import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";

import { noteChatTurnEnd, startChatDoorman, stopChatDoorman } from "../house-proof/chat.ts";
import { registerTopLevelSession, retireTopLevelSession } from "../house-proof/top-level-session-fence.ts";

// Retired says are remembered per room and session, so each test is its own session.
let sessions = 0;
let binding = { room: "refused-reply-room", spirit: "Kodo", session: "" };
const ENV = ["ATHANOR_HOST_URL", "ATHANOR_HOST_TOKEN", "ATHANOR_HOST_HOUSE_ID"] as const;
const HOP = { layer: "host", file: "crates/host/src/server.rs", line: 663, op: "parse_client_command" };
const INVALID_TURN = { class: "input_refused", code: "invalid_command", message: "chat turn is invalid", hops: [HOP] };
const WRITE_FAILED = { class: "configuration", code: "chat_write_failed", message: "chat checkpoint failed", hops: [HOP] };

type Line = { sequence: number; author: "operator" | "spirit"; authorName: string; text: string; turnId: string };
// One scripted answer per chat.turn: a failure body, "close" for a dropped socket, or absent to accept.
type TurnReply = Record<string, unknown> | "close";

let host: ReturnType<typeof fakeHost>;
let saved: Record<string, string | undefined> = {};
let warnings: ReturnType<typeof spyOn>;

function fakeHost() {
  const ring: Line[] = [];
  const commands: Array<Record<string, any>> = [];
  const turnReplies: TurnReply[] = [];
  let owner = true;
  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    fetch(request, server) {
      return server.upgrade(request) ? undefined : new Response("not a websocket", { status: 400 });
    },
    websocket: {
      message(socket, data) {
        const command = JSON.parse(String(data));
        commands.push(command);
        const type = String(command.command_or_event_type);
        const reply = (kind: string, extra: Record<string, unknown>) =>
          socket.send(JSON.stringify({ correlation_id: command.message_id, command_or_event_type: kind, ...extra }));
        if (type === "athanor.chat.subscribe") return reply("athanor.chat.snapshot", { messages: ring });
        if (type === "athanor.lifecycle.plan" && command.lifecycle_request.action === "chatNext") {
          // native_commands.rs: an instance that is not the chat owner gets no say.
          if (!owner) return reply("athanor.lifecycle.result", { result: { next: null, deliveryOwner: "other" } });
          const answered = new Set(ring.filter((line) => line.author === "spirit").map((line) => line.turnId));
          const next = ring.find((line) => line.author === "operator" && !answered.has(line.turnId)) ?? null;
          return reply("athanor.lifecycle.result", { result: { next } });
        }
        if (type === "athanor.lifecycle.plan" && command.lifecycle_request.action === "chatOutcome") {
          const answer = { text: `answer to ${command.lifecycle_request.sayId}`, thinking: [], outcome: "complete" };
          return reply("athanor.lifecycle.result", { result: { answer } });
        }
        if (type === "athanor.chat.turn") {
          const scripted = turnReplies.shift();
          if (scripted === "close") return socket.close();
          if (scripted) return reply("athanor.chat.command_failed", { failure: scripted });
          const turn = command.chat_turn;
          if (!ring.some((line) => line.author === "spirit" && line.turnId === turn.turnId)) {
            ring.push({ sequence: ring.length + 1, author: "spirit", authorName: turn.authorName, text: turn.text, turnId: turn.turnId });
          }
          return reply("athanor.chat.command_accepted", {});
        }
        if (type === "athanor.chat.draft") return reply("athanor.chat.command_accepted", {});
        reply(`${type}.command_refused`, { failure: { class: "input_refused", code: "unscripted", message: type, hops: [] } });
      },
    },
  });
  process.env.ATHANOR_HOST_URL = `ws://127.0.0.1:${server.port}`;
  return {
    server,
    ring,
    turnReplies,
    setOwner: (value: boolean) => { owner = value; },
    say: (turnId: string) => ring.push({ sequence: ring.length + 1, author: "operator", authorName: "Sol", text: `say ${turnId}`, turnId }),
    sent: (type: string) => commands.filter((command) => command.command_or_event_type === type),
  };
}

beforeEach(() => {
  binding = { ...binding, session: `refused-reply-session-${++sessions}` };
  saved = Object.fromEntries(ENV.map((key) => [key, process.env[key]]));
  process.env.ATHANOR_HOST_TOKEN = "test-only";
  process.env.ATHANOR_HOST_HOUSE_ID = "test-house";
  warnings = spyOn(console, "warn").mockImplementation(() => {});
  registerTopLevelSession(binding.room, binding.session);
  host = fakeHost();
});

afterEach(() => {
  stopChatDoorman(binding);
  retireTopLevelSession(binding.room, binding.session);
  host.server.stop(true);
  warnings.mockRestore();
  for (const key of ENV) {
    if (saved[key] === undefined) delete process.env[key]; else process.env[key] = saved[key];
  }
});

// The doorman's OMP side: the poll it registers and the says it injects.
function doorman() {
  const says: any[] = [];
  let poll!: () => Promise<void>;
  const ctx = {
    sessionManager: { getSessionId: () => binding.session },
    isIdle: () => true,
    setInterval: (callback: () => Promise<void>) => { poll = callback; return 1; },
    clearInterval() {},
  };
  startChatDoorman({ sendMessage: (message: any) => says.push({ ...message, role: "custom" }) }, ctx, binding);
  return {
    says,
    poll: () => poll(),
    // The say's turn ends with a settled assistant answer.
    finish: (say: any) => noteChatTurnEnd(binding, {
      messages: [say, { role: "assistant", content: [{ type: "text", text: "done" }], stopReason: "stop" }],
    }),
  };
}

const injected = (says: any[]) => says.map((say) => say.details.sayId);
const retireWarnings = () => warnings.mock.calls.map((args) => String(args[0])).filter((line) => line.includes("retired the reply"));

test("a reply refused for good is retired once, the open says behind it proceed oldest first, and the retired say never injects again", async () => {
  host.say("say-1");
  host.say("say-2");
  host.say("say-3");
  const room = doorman();

  await room.poll();
  host.turnReplies.push(INVALID_TURN);
  await room.finish(room.says[0]);

  expect(retireWarnings()).toEqual([expect.stringContaining("retired the reply to say say-1: the Host refused (invalid_command)")]);
  // Nothing marks the say answered: the ring still holds it as the oldest unanswered say.
  expect(host.ring.some((line) => line.author === "spirit" && line.turnId === "say-1")).toBe(false);
  // An ordinary poll reads no ring.
  const snapshots = () => host.sent("athanor.chat.subscribe").length;
  expect(snapshots()).toBe(0);

  // Two open says wait behind the retired head; the older one goes first.
  await room.poll();
  expect(injected(room.says)).toEqual(["say-1", "say-2"]);
  expect(snapshots()).toBe(1);
  await room.finish(room.says[1]);

  // The answered say is skipped too; the remaining open say comes through.
  await room.poll();
  expect(snapshots()).toBe(2);
  await room.finish(room.says[2]);
  await room.poll();
  await room.poll();
  // Every poll that meets the retired head pays exactly one ring read.
  expect(snapshots()).toBe(4);

  // A doorman stopped and restarted in the same session still never answers say-1.
  stopChatDoorman(binding);
  const restarted = doorman();
  await restarted.poll();
  expect(snapshots()).toBe(5);

  // Once the ring evicts the retired head, native selection answers alone,
  // though say-1 is still in local memory.
  host.say("say-4");
  host.ring.splice(host.ring.findIndex((line) => line.turnId === "say-1"), 1);
  await restarted.poll();

  expect(injected(room.says)).toEqual(["say-1", "say-2", "say-3"]);
  expect(injected(restarted.says)).toEqual(["say-4"]);
  expect(snapshots()).toBe(5);
  expect(host.sent("athanor.chat.turn").map((command) => command.chat_turn.turnId)).toEqual(["say-1", "say-2", "say-3"]);
  expect(retireWarnings()).toHaveLength(1);
});

test("a chat owner denial injects nothing, retired say or not", async () => {
  host.say("say-1");
  host.say("say-2");
  const room = doorman();
  await room.poll();
  host.turnReplies.push(INVALID_TURN);
  await room.finish(room.says[0]);

  host.setOwner(false);
  await room.poll();
  await room.poll();

  expect(injected(room.says)).toEqual(["say-1"]);
  expect(host.sent("athanor.chat.subscribe")).toHaveLength(0);
});

test("a dropped socket or a refusal that can clear retries the identical report, then the next say proceeds", async () => {
  host.say("say-1");
  host.say("say-2");
  const room = doorman();
  await room.poll();
  host.turnReplies.push("close", WRITE_FAILED);

  await room.finish(room.says[0]);
  await room.poll();
  expect(injected(room.says)).toEqual(["say-1"]);
  await room.poll();
  await room.poll();

  const reports = host.sent("athanor.chat.turn");
  expect(reports).toHaveLength(3);
  expect(new Set(reports.map((command) => JSON.stringify([command.message_id, command.idempotency_key, command.chat_turn]))).size).toBe(1);
  expect(host.ring.filter((line) => line.author === "spirit").map((line) => line.turnId)).toEqual(["say-1"]);
  expect(injected(room.says)).toEqual(["say-1", "say-2"]);
  expect(retireWarnings()).toEqual([]);
});
