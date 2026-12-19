// Pure parsers for displayed Athanor custom message rows.
//
// Renderers read structured `message.details` first and fall back to parsing
// `message.content` so sessions recorded before details enrichment still render
// cleanly with zero raw `<athanor-attention>` tags. None of these helpers ever
// mutate `message.content`: the spirit and Orihon always see the original text.

type JsonRecord = Record<string, unknown>;

function asRecord(value: unknown): JsonRecord {
  return value && typeof value === "object" && !Array.isArray(value) ? (value as JsonRecord) : {};
}

function cleanText(value: unknown): string {
  return typeof value === "string" ? value.trim() : "";
}

function numberOrNull(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

/** Extract plain text from a custom message's string or content-part array. */
export function rawMessageText(content: unknown): string {
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return "";

  return content
    .filter((part: any) => part?.type === "text" && typeof part.text === "string")
    .map((part: any) => part.text)
    .join("\n");
}

/** Remove `<athanor-attention>` wrapper tags without altering the inner prose. */
export function stripAttentionTags(content: unknown): string {
  const raw = rawMessageText(content);

  return raw
    .replace(/<\/?athanor-attention>\s*/gi, "")
    .trim();
}

/**
 * Split a message that prefixes a routing `<athanor-attention>...</athanor-attention>`
 * header ahead of body text (used by `athanor-chat-say`).
 */
export function extractAttentionParts(content: unknown): { attention: string; body: string } {
  const raw = rawMessageText(content);
  const match = raw.match(/<athanor-attention>([\s\S]*?)<\/athanor-attention>\s*([\s\S]*)/i);

  if (!match) return { attention: "", body: stripAttentionTags(raw) };

  return {
    attention: match[1]!.trim(),
    body: match[2]!.trim(),
  };
}

/** Shorten an ISO-8601 UTC timestamp to `YYYY-MM-DD HH:MM UTC` for card headers. */
export function compactTimestamp(value: string): string {
  const trimmed = value.trim();

  if (!trimmed) return "";

  const match = trimmed.match(/^(\d{4}-\d{2}-\d{2})T(\d{2}:\d{2})(?::\d{2}(?:\.\d+)?)?Z$/);

  return match ? `${match[1]} ${match[2]} UTC` : trimmed;
}

/** Format a GitHub issue URL as `Quest #N`, falling back to `Quest` for other links. */
export function questLabel(url: string): string {
  const match = url.match(/\/issues\/(\d+)(?:[/?#]|$)/);

  return match ? `Quest #${match[1]}` : "Quest";
}

export type WatchNoticeView = {
  host: string;
  ompVersion: string;
  main: string;
  redSince: string;
  at: string;
  failures: string[];
  quest: string | null;
  fallbackBody: string;
};

export function parseWatchNotice(message: any): WatchNoticeView {
  const details = asRecord(message?.details);
  const plain = stripAttentionTags(message?.content);
  const lines = plain.split(/\r?\n/).map((line) => line.trim()).filter(Boolean);

  const firstMatch = lines[0]?.match(/^The OMP compat watch on (.+?) is red since (.+?)\. Its last run was at (.+?)\.?$/);
  const secondMatch = lines[1]?.match(/^(.+?) with the adapter at main ([0-9a-f]+) fails:\s*(.+?)\.?$/i);
  const questLine = lines.find((line) => line.startsWith("Quest: "));

  const host = cleanText(details.host) || firstMatch?.[1] || "";
  const redSince = cleanText(details.redSince) || firstMatch?.[2] || "";
  const at = cleanText(details.at) || firstMatch?.[3] || "";
  const ompVersion = cleanText(details.ompVersion) || secondMatch?.[1] || "";
  const main = cleanText(details.main) || secondMatch?.[2] || "";
  const quest = cleanText(details.quest) || (questLine ? questLine.slice("Quest: ".length).trim() : "") || null;

  const detailFailures = Array.isArray(details.failures)
    ? details.failures.map((item) => cleanText(item)).filter(Boolean)
    : [];
  const parsedFailures = secondMatch?.[3]
    ? secondMatch[3].split(/;\s*/).map((item) => item.trim()).filter(Boolean)
    : [];

  return {
    host,
    ompVersion,
    main,
    redSince,
    at,
    failures: detailFailures.length > 0 ? detailFailures : parsedFailures,
    quest,
    fallbackBody: plain,
  };
}

export type BoatDoorView = {
  lines: string[];
  sayId: string | null;
};

export function parseBoatDoorNotice(message: any): BoatDoorView {
  const details = asRecord(message?.details);
  const plain = stripAttentionTags(message?.content);
  const lines = plain.split(/\r?\n/).map((line) => line.trim()).filter(Boolean);

  return {
    lines,
    sayId: cleanText(details.sayId) || null,
  };
}

export type ChatSayView = {
  authorName: string;
  sayId: string | null;
  sequence: number | null;
  body: string;
};

export function parseChatSay(message: any): ChatSayView {
  const details = asRecord(message?.details);
  const { attention, body } = extractAttentionParts(message?.content);
  const headerMatch = attention.match(/^Chat surface message from (.+?) \(say ([^)]+)\)\.?/m);

  return {
    authorName: cleanText(details.authorName) || headerMatch?.[1]?.trim() || "Operator",
    sayId: cleanText(details.sayId) || headerMatch?.[2]?.trim() || null,
    sequence: numberOrNull(details.sequence),
    body: body || stripAttentionTags(message?.content),
  };
}

export type HallwayKnockView = {
  fromRoom: string;
  recipientRoom: string;
  hallway: string;
  thread: string;
  messageId: number | null;
  knockId: string;
  parentKnockId: string | null;
  turnIndex: number | null;
  maxTurns: number | null;
  fallbackBody: string;
};

function bulletField(plain: string, label: string): string {
  const match = plain.match(new RegExp(`^-\\s*${label}:\\s*(.+)$`, "mi"));

  return match ? match[1]!.trim() : "";
}

export function parseHallwayKnock(message: any): HallwayKnockView {
  const details = asRecord(message?.details);
  const plain = stripAttentionTags(message?.content);
  const turnText = bulletField(plain, "exchange turn");
  const turnMatch = turnText.match(/^(\d+)\s*\/\s*(\d+)$/);
  const parsedMessageId = Number(bulletField(plain, "message"));

  return {
    fromRoom: cleanText(details.fromRoom) || bulletField(plain, "from room"),
    recipientRoom: cleanText(details.recipientRoom),
    hallway: cleanText(details.hallway) || bulletField(plain, "hallway"),
    thread: cleanText(details.thread) || bulletField(plain, "thread"),
    messageId: numberOrNull(details.messageId) ?? (Number.isSafeInteger(parsedMessageId) && parsedMessageId > 0 ? parsedMessageId : null),
    knockId: cleanText(details.knockId) || bulletField(plain, "knock"),
    parentKnockId: cleanText(details.parentKnockId) || null,
    turnIndex: numberOrNull(details.turnIndex) ?? (turnMatch ? Number(turnMatch[1]) : null),
    maxTurns: numberOrNull(details.maxTurns) ?? (turnMatch ? Number(turnMatch[2]) : null),
    fallbackBody: plain,
  };
}

export type RestartContinuationView = {
  mode: string;
  reason: string;
  idLabel: "restart" | "intent";
  idValue: string;
  via: string;
  predecessorInstanceId: string | null;
  lines: string[];
};

export function parseRestartContinuation(message: any): RestartContinuationView {
  const details = asRecord(message?.details);
  const plain = stripAttentionTags(message?.content);
  const lines = plain.split(/\r?\n/).map((line) => line.trim()).filter(Boolean);

  const restartId = cleanText(details.restartId);
  const intentId = cleanText(details.intentId);
  const reasonLine = lines.find((line) => line.startsWith("Reason given: "));
  const modeMatch = lines[0]?.match(/mode\s+(resume|fresh)/i);
  const viaTern = Boolean(restartId) || /new Tern tab/i.test(plain);

  return {
    mode: cleanText(details.mode) || modeMatch?.[1] || "",
    reason: cleanText(details.reason) || (reasonLine ? reasonLine.slice("Reason given: ".length).trim() : ""),
    idLabel: restartId ? "restart" : "intent",
    idValue: restartId || intentId,
    via: viaTern ? "Tern tab" : "keeper",
    predecessorInstanceId: cleanText(details.predecessorInstanceId) || null,
    lines,
  };
}

export type WorkerNoticeView = {
  kind: "retired_complete" | "retired_incomplete" | "settlement_failed" | "generic";
  agent: string;
  bookId: string;
  instanceId: string;
  nativeStatus: string;
  error: string;
  lines: string[];
};

export function parseWorkerNotice(message: any): WorkerNoticeView {
  const details = asRecord(message?.details);
  const plain = stripAttentionTags(message?.content);
  const lines = plain.split(/\r?\n/).map((line) => line.trim()).filter(Boolean);
  const first = lines[0] ?? "";

  const detailKind = cleanText(details.kind);
  const retiredMatch = first.match(/^Worker (.+?) \(book ([^,]+), instance ([^)]+)\) retired with (a complete|an INCOMPLETE) handoff \(native status ([^)]+)\)/);
  const failedMatch = first.match(/^Worker lifecycle settlement for book ([^,]+), instance ([^ ]+) \(native status ([^)]+)\) failed:\s*(.+?)\.?$/);

  let kind: WorkerNoticeView["kind"] = "generic";
  if (detailKind === "retired_complete" || detailKind === "retired_incomplete" || detailKind === "settlement_failed") {
    kind = detailKind;
  } else if (retiredMatch) {
    kind = retiredMatch[4] === "a complete" ? "retired_complete" : "retired_incomplete";
  } else if (failedMatch) {
    kind = "settlement_failed";
  }

  return {
    kind,
    agent: cleanText(details.agent) || retiredMatch?.[1] || "",
    bookId: cleanText(details.bookId) || retiredMatch?.[2] || failedMatch?.[1] || "",
    instanceId: cleanText(details.instanceId) || retiredMatch?.[3] || failedMatch?.[2] || "",
    nativeStatus: cleanText(details.nativeStatus) || retiredMatch?.[5] || failedMatch?.[3] || "",
    error: cleanText(details.error) || failedMatch?.[4] || "",
    lines,
  };
}

export type ModeDoorView = {
  from: string | null;
  to: string;
  lines: string[];
};

export function parseModeDoor(message: any): ModeDoorView {
  const details = asRecord(message?.details);
  const plain = stripAttentionTags(message?.content);
  const lines = plain.split(/\r?\n/).map((line) => line.trim()).filter(Boolean);
  const inferred = lines[0]?.match(/^(Work|Mixed|Conversation|Quiet) mode\./i)?.[1]?.toLowerCase() ?? "";

  return {
    from: cleanText(details.from) || null,
    to: cleanText(details.to) || inferred || "active",
    lines,
  };
}
