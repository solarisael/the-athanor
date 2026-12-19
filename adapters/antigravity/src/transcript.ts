// Antigravity's conversation transcript (transcriptPath, JSONL) reduced to the
// visible user and assistant turns.
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";

export type TranscriptMessage = {
  role: "user" | "assistant";
  // agy:<conversationId>:<role>:<step_index>:<text digest>. Antigravity never
  // renumbers a step, so the id holds across reads and changes with the text.
  id: string;
  text: string;
  timestamp?: string;
};

export type UserTurn = { turnId: string; prompt: string };

const USER_REQUEST = /<USER_REQUEST>\s*([\s\S]*?)\s*<\/USER_REQUEST>/;

function digest(text: string): string {
  return createHash("sha256").update(text).digest("hex").slice(0, 16);
}

/** The operator's prompt inside Antigravity's USER_INPUT envelope. */
export function stripAntigravityUserWrapper(content: string): string {
  const match = USER_REQUEST.exec(content);

  if (match) return match[1].trim();

  return content
    .replace(/<ADDITIONAL_METADATA>[\s\S]*?<\/ADDITIONAL_METADATA>/g, "")
    .replace(/<USER_SETTINGS_CHANGE>[\s\S]*?<\/USER_SETTINGS_CHANGE>/g, "")
    .trim();
}

function parseLine(line: string): Record<string, unknown> | null {
  if (!line.trim()) return null;

  try {
    const value = JSON.parse(line);

    return value && typeof value === "object" && !Array.isArray(value) ? value : null;
  } catch {
    // Antigravity appends while a hook reads; the torn last line is read
    // whole by the next hook.
    return null;
  }
}

function visibleMessage(entry: Record<string, unknown>, conversationId: string): TranscriptMessage | null {
  const step = entry.step_index;
  const content = typeof entry.content === "string" ? entry.content : "";

  if (typeof step !== "number" || !Number.isInteger(step)) return null;

  let role: TranscriptMessage["role"];
  let text: string;

  if (entry.type === "USER_INPUT" && entry.source === "USER_EXPLICIT") {
    role = "user";
    text = stripAntigravityUserWrapper(content);
  } else if (entry.type === "PLANNER_RESPONSE" && entry.source === "MODEL") {
    role = "assistant";
    text = content.trim();
  } else {
    return null;
  }

  if (!text) return null;

  const timestamp = typeof entry.created_at === "string" && entry.created_at ? entry.created_at : undefined;

  return { role, id: `agy:${conversationId}:${role}:${step}:${digest(text)}`, text, timestamp };
}

/**
 * The visible turns of a transcript, in step order. Hook injections (system
 * messages), tool output, and planner steps that only call tools carry no
 * visible text and are left out.
 */
export function parseAntigravityTranscript(raw: string, conversationId: string): TranscriptMessage[] {
  const messages: TranscriptMessage[] = [];

  for (const line of raw.split(/\r?\n/)) {
    const entry = parseLine(line);
    const message = entry && visibleMessage(entry, conversationId);

    if (message) messages.push(message);
  }

  return messages;
}

/** The visible turns in `transcriptPath`; none while the file does not exist. */
export function readAntigravityTranscript(transcriptPath: string, conversationId: string): TranscriptMessage[] {
  let raw: string;

  try {
    raw = readFileSync(transcriptPath, "utf8");
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return [];

    throw error;
  }

  return parseAntigravityTranscript(raw, conversationId);
}

/**
 * The turn PreInvocation prepares. `lastUserInput` names it; the transcript
 * gives it its stable id once the latest logged prompt is that input. Until
 * then the id derives from the input alone.
 */
export function currentUserTurn(
  messages: TranscriptMessage[],
  conversationId: string,
  lastUserInput: string | undefined,
): UserTurn | null {
  const prompt = lastUserInput?.trim() ?? "";
  const latest = messages.findLast((message) => message.role === "user");

  if (latest && (!prompt || latest.text === prompt)) return { turnId: latest.id, prompt: latest.text };
  if (!prompt) return null;

  return { turnId: `agy:${conversationId}:user:pending:${digest(prompt)}`, prompt };
}

/** The id of the latest user turn with an assistant answer after it. */
export function lastAnsweredTurnId(messages: TranscriptMessage[]): string | null {
  let answered = false;

  for (let index = messages.length - 1; index >= 0; index--) {
    if (messages[index].role === "assistant") answered = true;
    else if (answered) return messages[index].id;
  }

  return null;
}
