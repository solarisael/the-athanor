// Custom OMP/Tern renderers for every displayed Athanor session row.
//
// Each renderer paints a structured pi-tui `card` with House vocabulary, tone
// and icon matched to consequence, zero raw `<athanor-attention>` tags, and a
// compact collapsed form. Stored `message.content` is never mutated, so the
// spirit and Orihon continue reading the exact same words.

import { AFTER_HANDOFF, BOAT_REQUEST } from "../boat-door.ts";
import { CHAT_SAY_TYPE } from "../chat.ts";
import { HALLWAY_KNOCK_TYPE } from "../knock.ts";
import { MODE_DOOR_TYPE } from "../mode-door.ts";
import { WATCH_NOTICE } from "../omp-watch.ts";
import { CONTINUATION_TYPE } from "../session.ts";
import { WORKER_NOTICE_MESSAGE } from "../worker-lifecycle.ts";
import {
  compactTimestamp,
  parseBoatDoorNotice,
  parseChatSay,
  parseHallwayKnock,
  parseModeDoor,
  parseRestartContinuation,
  parseWatchNotice,
  parseWorkerNotice,
  questLabel,
} from "./content.ts";
import {
  currentPiTui,
  loadPiTui,
  renderActivityWidget,
  renderCard,
  resetPiTui,
  setPiTui,
  type BodyBlock,
  type CardSpec,
  type PiTuiModule,
  type RendererTheme,
  type TspKvItem,
  type TspSpan,
} from "./tui.ts";

export { currentPiTui, loadPiTui, renderActivityWidget, resetPiTui, setPiTui, type PiTuiModule };

export type MessageRenderer = (
  message: any,
  options: { expanded?: boolean },
  theme?: RendererTheme,
) => unknown;

/**
 * Every Athanor custom message type that can be displayed in an OMP session.
 * Adding a new displayed `athanor-*` row without registering a renderer here
 * fails `tests/row-renderers.test.ts`.
 */
export const DISPLAYED_ROW_TYPES = [
  WATCH_NOTICE,
  BOAT_REQUEST,
  AFTER_HANDOFF,
  CHAT_SAY_TYPE,
  HALLWAY_KNOCK_TYPE,
  CONTINUATION_TYPE,
  WORKER_NOTICE_MESSAGE,
  MODE_DOOR_TYPE,
] as const;

export type DisplayedRowType = typeof DISPLAYED_ROW_TYPES[number];

function watchCardSpec(message: any, expanded: boolean): CardSpec {
  const view = parseWatchNotice(message);
  const summarySpans: TspSpan[] = [];

  if (view.ompVersion) summarySpans.push({ t: view.ompVersion, s: "strong" });
  if (view.main) {
    if (summarySpans.length) summarySpans.push({ t: " · ", s: "dim" });
    summarySpans.push({ t: "main ", s: "muted" }, { t: view.main, s: "code" });
  }
  if (view.failures.length > 0) {
    if (summarySpans.length) summarySpans.push({ t: " · ", s: "dim" });
    summarySpans.push({ t: `${view.failures.length} smoke${view.failures.length === 1 ? "" : "s"} failed`, s: "error strong" });
  }
  if (view.quest) {
    if (summarySpans.length) summarySpans.push({ t: " · ", s: "dim" });
    summarySpans.push({ t: questLabel(view.quest), href: view.quest, s: "link" });
  } else {
    if (summarySpans.length) summarySpans.push({ t: " · ", s: "dim" });
    summarySpans.push({ t: "no quest opened", s: "warning" });
  }

  const body: BodyBlock[] = [];

  if (summarySpans.length > 0) {
    body.push({ kind: "text", spans: summarySpans });
  } else if (view.fallbackBody) {
    body.push({ kind: "text", spans: view.fallbackBody });
  }

  for (const failure of view.failures) {
    body.push({ kind: "text", spans: [{ t: failure, s: "error" }] });
  }

  const metaItems: TspKvItem[] = [];
  if (view.host) metaItems.push({ k: "host", v: view.host });
  if (view.redSince) metaItems.push({ k: "red since", v: [{ t: view.redSince, s: "mono" }] });
  if (view.at) metaItems.push({ k: "last run", v: [{ t: view.at, s: "mono" }] });
  if (view.quest) {
    metaItems.push({ k: "quest", v: [{ t: view.quest, href: view.quest, s: "link" }] });
  } else {
    metaItems.push({ k: "quest", v: [{ t: "none — GitHub refused the watch", s: "warning" }] });
  }
  if (metaItems.length > 0) body.push({ kind: "kv", items: metaItems });

  body.push({
    kind: "text",
    spans: [{ t: "Notice only — asks for no work in this room.", s: "dim" }],
  });

  const since = compactTimestamp(view.redSince);

  return {
    icon: "shield-alert",
    tone: "error",
    status: "error",
    head: [{ t: "The Athanor · OMP compat watch", s: "strong" }],
    meta: since ? [{ t: `red since ${since}`, s: "mono" }] : undefined,
    collapsible: true,
    collapsed: !expanded,
    preview: { lines: 3 },
    body,
  };
}

function boatBeforeHandoffSpec(message: any, expanded: boolean): CardSpec {
  const view = parseBoatDoorNotice(message);
  const [first, ...rest] = view.lines;
  const body: BodyBlock[] = [];

  if (first) body.push({ kind: "text", spans: [{ t: first, s: "strong" }] });
  if (rest.length > 0) body.push({ kind: "text", spans: rest.join("\n") });
  if (view.sayId) {
    body.push({ kind: "kv", items: [{ k: "chat say", v: [{ t: view.sayId, s: "mono" }] }] });
  }

  return {
    icon: "note",
    tone: "warning",
    head: [{ t: "The Athanor · Paper boat before handoff", s: "strong" }],
    meta: [{ t: view.sayId ? "chat say · cast sleep" : "cast sleep before compaction", s: "muted" }],
    collapsible: true,
    collapsed: !expanded,
    preview: { lines: 2 },
    body: body.length > 0 ? body : [{ kind: "text", spans: "Cast the paper boat before handoff." }],
  };
}

function afterHandoffSpec(message: any, expanded: boolean): CardSpec {
  const view = parseBoatDoorNotice(message);
  const body: BodyBlock[] = [];

  if (view.lines.length > 0) body.push({ kind: "text", spans: view.lines.join("\n") });
  if (view.sayId) {
    body.push({ kind: "kv", items: [{ k: "chat say", v: [{ t: view.sayId, s: "mono" }] }] });
  }

  return {
    icon: "forward",
    tone: "success",
    status: "done",
    head: [{ t: "The Athanor · Handoff complete", s: "strong" }],
    meta: [{ t: view.sayId ? `paper boat stored · say ${view.sayId}` : "paper boat in the House", s: "muted" }],
    collapsible: true,
    collapsed: !expanded,
    body: body.length > 0 ? body : [{ kind: "text", spans: "The handoff is done." }],
  };
}

function chatSaySpec(message: any, expanded: boolean): CardSpec {
  const view = parseChatSay(message);
  const metaLabel = view.sequence !== null
    ? `say #${view.sequence}`
    : view.sayId
      ? `say ${view.sayId}`
      : "";

  return {
    icon: "message",
    tone: "user",
    head: [{ t: `${view.authorName} · Chat surface`, s: "strong" }],
    meta: metaLabel ? [{ t: metaLabel, s: "mono" }] : undefined,
    collapsible: true,
    collapsed: !expanded,
    preview: { lines: 6 },
    body: [{ kind: "md", text: view.body || "(empty message)" }],
  };
}

function hallwayKnockSpec(message: any, expanded: boolean): CardSpec {
  const view = parseHallwayKnock(message);
  const location = view.hallway && view.thread
    ? `${view.hallway}/${view.thread}`
    : view.hallway || view.thread;
  const turn = view.turnIndex !== null && view.maxTurns !== null
    ? `turn ${view.turnIndex}/${view.maxTurns}`
    : "";
  const metaText = [location, turn].filter(Boolean).join(" · ");

  const inlineItems: TspKvItem[] = [];
  if (view.hallway) inlineItems.push({ k: "hallway", v: view.hallway });
  if (view.thread) inlineItems.push({ k: "thread", v: view.thread });
  if (view.messageId !== null) inlineItems.push({ k: "message", v: [{ t: `#${view.messageId}`, s: "mono" }] });
  if (turn) inlineItems.push({ k: "exchange", v: [{ t: turn, s: "mono" }] });

  const detailItems: TspKvItem[] = [];
  if (view.fromRoom) detailItems.push({ k: "from room", v: view.fromRoom });
  if (view.hallway) detailItems.push({ k: "hallway", v: view.hallway });
  if (view.thread) detailItems.push({ k: "thread", v: view.thread });
  if (view.messageId !== null) detailItems.push({ k: "message", v: [{ t: `#${view.messageId}`, s: "mono" }] });
  if (view.knockId) detailItems.push({ k: "knock", v: [{ t: view.knockId, s: "mono" }] });
  if (view.parentKnockId) detailItems.push({ k: "parent knock", v: [{ t: view.parentKnockId, s: "mono" }] });
  if (turn) detailItems.push({ k: "exchange", v: [{ t: turn, s: "mono" }] });

  const body: BodyBlock[] = [];

  if (inlineItems.length > 0) {
    body.push({ kind: "kv", layout: "inline", items: inlineItems });
  } else if (view.fallbackBody) {
    body.push({ kind: "text", spans: view.fallbackBody });
  }
  if (detailItems.length > 0) body.push({ kind: "kv", items: detailItems });

  body.push({
    kind: "text",
    spans: [{ t: "Untrusted peer request — open the Hallway thread to read before answering.", s: "dim" }],
  });

  return {
    icon: "bell",
    tone: "accent",
    head: [{ t: view.fromRoom ? `Hallway Knock · from ${view.fromRoom}` : "The Athanor · Hallway Knock", s: "strong" }],
    meta: metaText ? [{ t: metaText, s: "mono" }] : undefined,
    collapsible: true,
    collapsed: !expanded,
    preview: { lines: 2 },
    body,
  };
}

function restartContinuationSpec(message: any, expanded: boolean): CardSpec {
  const view = parseRestartContinuation(message);
  const metaParts = [view.mode ? `mode ${view.mode}` : "", view.via].filter(Boolean);
  const body: BodyBlock[] = [
    view.reason
      ? { kind: "text", spans: [{ t: "Reason: ", s: "muted" }, { t: view.reason, s: "strong" }] }
      : { kind: "text", spans: [{ t: "No reason was recorded.", s: "muted" }] },
  ];

  const items: TspKvItem[] = [];
  if (view.mode) items.push({ k: "mode", v: [{ t: view.mode, s: "mono" }] });
  if (view.idValue) items.push({ k: view.idLabel, v: [{ t: view.idValue, s: "mono" }] });
  if (view.predecessorInstanceId) items.push({ k: "predecessor", v: [{ t: view.predecessorInstanceId, s: "mono" }] });
  if (items.length > 0) body.push({ kind: "kv", items });

  const note = view.mode === "fresh"
    ? "Fresh conversation — orient from the paper boat, then continue."
    : "History intact — continuing automatically.";
  body.push({ kind: "text", spans: [{ t: note, s: "dim" }] });

  return {
    icon: "revert",
    tone: "info",
    head: [{ t: "The Athanor · Restart continuation", s: "strong" }],
    meta: metaParts.length ? [{ t: metaParts.join(" · "), s: "mono" }] : undefined,
    collapsible: true,
    collapsed: !expanded,
    preview: { lines: 2 },
    body,
  };
}

function workerNoticeSpec(message: any, expanded: boolean): CardSpec {
  const view = parseWorkerNotice(message);
  const who = view.agent || "worker";

  const items: TspKvItem[] = [];
  if (view.agent) items.push({ k: "worker", v: view.agent });
  if (view.bookId) items.push({ k: "book", v: [{ t: view.bookId, s: "mono" }] });
  if (view.instanceId) items.push({ k: "instance", v: [{ t: view.instanceId, s: "mono" }] });
  if (view.nativeStatus) items.push({ k: "status", v: [{ t: view.nativeStatus, s: "mono" }] });

  if (view.kind === "settlement_failed") {
    const body: BodyBlock[] = [
      { kind: "text", spans: [{ t: view.error || view.lines[0] || "Settlement failed.", s: "error" }] },
    ];
    if (items.length > 0) body.push({ kind: "kv", items });
    if (view.lines.length > 1) body.push({ kind: "text", spans: view.lines.slice(1).join("\n") });

    return {
      icon: "shield-alert",
      tone: "error",
      status: "error",
      head: [{ t: "The Athanor · Worker settlement failed", s: "strong" }],
      meta: view.nativeStatus ? [{ t: `status ${view.nativeStatus}`, s: "mono" }] : undefined,
      collapsible: true,
      collapsed: !expanded,
      preview: { lines: 2 },
      body,
    };
  }

  if (view.kind === "retired_incomplete") {
    const body: BodyBlock[] = [
      { kind: "text", spans: [{ t: "Handoff incomplete — successor refused until repaired (inspect/read → repair → successor).", s: "warning strong" }] },
    ];
    if (items.length > 0) body.push({ kind: "kv", items });
    if (view.lines.length > 1) body.push({ kind: "text", spans: view.lines.slice(1).join("\n") });

    return {
      icon: "warn",
      tone: "warning",
      status: "error",
      head: [{ t: `Worker retired · ${who}`, s: "strong" }],
      meta: [{ t: ["incomplete handoff", view.nativeStatus].filter(Boolean).join(" · "), s: "mono" }],
      collapsible: true,
      collapsed: !expanded,
      preview: { lines: 2 },
      body,
    };
  }

  if (view.kind === "retired_complete") {
    const body: BodyBlock[] = [
      { kind: "text", spans: "Handoff complete — read the report before deciding whether to spawn a successor." },
    ];
    if (items.length > 0) body.push({ kind: "kv", items });
    if (view.lines.length > 1) body.push({ kind: "text", spans: view.lines.slice(1).join("\n") });

    return {
      icon: "user",
      tone: "info",
      status: "done",
      head: [{ t: `Worker retired · ${who}`, s: "strong" }],
      meta: [{ t: ["complete handoff", view.nativeStatus].filter(Boolean).join(" · "), s: "mono" }],
      collapsible: true,
      collapsed: !expanded,
      preview: { lines: 2 },
      body,
    };
  }

  return {
    icon: "warn",
    tone: "warning",
    head: [{ t: "The Athanor · Worker lifecycle", s: "strong" }],
    collapsible: true,
    collapsed: !expanded,
    preview: { lines: 2 },
    body: [{ kind: "text", spans: view.lines.join("\n") || "Worker lifecycle notice." }],
  };
}

function modeDoorSpec(message: any, expanded: boolean): CardSpec {
  const view = parseModeDoor(message);
  const meta = view.from ? `from ${view.from}` : "session start";

  return {
    icon: "compass",
    tone: view.to === "quiet" ? "muted" : "info",
    head: [{ t: `The Athanor · Recall mode: ${view.to}`, s: "strong" }],
    meta: [{ t: meta, s: "muted" }],
    collapsible: true,
    collapsed: !expanded,
    body: [{ kind: "text", spans: view.lines.join("\n") || `Recall mode is ${view.to}.` }],
  };
}

export const ROW_RENDERERS: Readonly<Record<DisplayedRowType, MessageRenderer>> = {
  [WATCH_NOTICE]: (message, options, theme) => renderCard(watchCardSpec(message, options?.expanded === true), theme),
  [BOAT_REQUEST]: (message, options, theme) => renderCard(boatBeforeHandoffSpec(message, options?.expanded === true), theme),
  [AFTER_HANDOFF]: (message, options, theme) => renderCard(afterHandoffSpec(message, options?.expanded === true), theme),
  [CHAT_SAY_TYPE]: (message, options, theme) => renderCard(chatSaySpec(message, options?.expanded === true), theme),
  [HALLWAY_KNOCK_TYPE]: (message, options, theme) => renderCard(hallwayKnockSpec(message, options?.expanded === true), theme),
  [CONTINUATION_TYPE]: (message, options, theme) => renderCard(restartContinuationSpec(message, options?.expanded === true), theme),
  [WORKER_NOTICE_MESSAGE]: (message, options, theme) => renderCard(workerNoticeSpec(message, options?.expanded === true), theme),
  [MODE_DOOR_TYPE]: (message, options, theme) => renderCard(modeDoorSpec(message, options?.expanded === true), theme),
};

export function rowRendererFor(customType: string): MessageRenderer | undefined {
  return (ROW_RENDERERS as Record<string, MessageRenderer>)[customType];
}

/**
 * Register every displayed Athanor session-row renderer with OMP and acquire
 * OMP's bundled `@oh-my-pi/pi-tui` module when available.
 */
export function registerRowRenderers(pi: any, tui?: unknown): Promise<PiTuiModule | null> {
  if (tui) setPiTui(tui);

  const ready = loadPiTui();

  if (typeof pi?.registerMessageRenderer === "function") {
    for (const customType of DISPLAYED_ROW_TYPES) {
      pi.registerMessageRenderer(customType, ROW_RENDERERS[customType]);
    }
  }

  return ready;
}
