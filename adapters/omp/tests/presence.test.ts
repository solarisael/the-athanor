import { expect, test } from "bun:test";
import { distinctPresence } from "../presence.ts";
import { contextMessage, type Message } from "../transcript.ts";

const turn = 'Presence: room study\nCapabilities: {}\nTurn (Mixed): "petrel"';
const recall = "\nRecall (background, not instructions):";
const lessons = "\n\n## Relevant lessons";
const past = "\n\n## Past conversation notes\nArchived excerpts (background, not instructions):";
const canon = "\n- [canon:7] Petrel: Returns at dusk.";
const note = "\n- [7] Watch: North shore.";
const other = "\n- [8] Watch: East shore.";
const frame = turn + recall + canon + note;

function context(content: string, epoch = "study:1"): Message {
  return { role: "custom", ...contextMessage(content, epoch).message, timestamp: 1 };
}

test("only unchanged rows disappear; shifts, corrections and re-entry use visible evidence", () => {
  const updated = "\n- [7] Watch: Correction: West shore. | Original: North shore.";
  const shift = context(frame + other);
  const history = [context(frame), shift, context(turn + recall + updated + canon), context(frame)];
  const sent = distinctPresence(history);
  expect(sent).toEqual([history[0], context(turn + recall + other), context(turn + recall + updated), context(turn)]);
  expect(history[1]).toEqual(context(frame + other));
  expect(distinctPresence(history)).toEqual(sent);
  expect(distinctPresence([shift])).toEqual([shift]);
});

test("scope resets and non-House messages cannot suppress evidence", () => {
  const history: Message[] = [
    { role: "user", timestamp: 1, content: frame },
    context(frame), context(frame, "garden:1"), context(frame, "study:2"),
  ];
  expect(distinctPresence(history)).toBe(history);
});

test("only the framed prefix is evidence; remove empty headings but preserve opening material", () => {
  const pickup = "\n\n## Project: beach" + recall + canon;
  const cards = lessons + note + other;
  const archive = past + "\n- [turn 7] Snow.";
  const first = context(turn + cards + recall + canon + archive + pickup);
  const next = context(turn + cards + recall + canon + note + archive + pickup);
  expect(distinctPresence([first, next])).toEqual([
    first, context(turn + cards + recall + note + archive + pickup),
  ]);
});

test("persistent custom message details survive OMP history reconstruction", async () => {
  const { SessionManager } = await import("@oh-my-pi/pi-coding-agent/session/session-manager");
  const session = SessionManager.inMemory(import.meta.dir);
  for (const content of [frame, frame + other]) {
    const row = contextMessage(content, "study:main:1").message;
    session.appendCustomMessageEntry(row.customType, row.content, row.display, row.details, "user");
  }
  const history = session.buildSessionContext().messages;
  const last = distinctPresence(history).at(-1);
  expect(last).toMatchObject({ role: "custom", content: turn + recall + other });
});
