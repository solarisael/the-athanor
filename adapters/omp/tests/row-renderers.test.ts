import { afterEach, describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";

import solarisaelHouseProof from "../index.ts";
import { AFTER_HANDOFF, BOAT_REQUEST } from "../house-proof/boat-door.ts";
import { CHAT_SAY_TYPE } from "../house-proof/chat.ts";
import { HALLWAY_KNOCK_TYPE } from "../house-proof/knock.ts";
import { MODE_DOOR_TYPE } from "../house-proof/mode-door.ts";
import { WATCH_NOTICE } from "../house-proof/omp-watch.ts";
import { CONTINUATION_TYPE } from "../house-proof/session.ts";
import { WORKER_NOTICE_MESSAGE } from "../house-proof/worker-lifecycle.ts";
import {
  DISPLAYED_ROW_TYPES,
  registerRowRenderers,
  renderActivityWidget,
  resetPiTui,
  ROW_RENDERERS,
  setPiTui,
} from "../house-proof/row-renderers/index.ts";

const ADAPTER_ROOT = path.resolve(import.meta.dir, "..");
const SKIP_DIRS = new Set(["tests", "compat", "evals", "node_modules", "starter-room"]);

type FakeNode = { kind: string; props: Record<string, unknown> };

function installFakePiTui(): { isUiNode: (v: unknown) => boolean } {
  const tag = Symbol("fake-ui-node");
  const fake = {
    jsx(kind: string, props: Record<string, unknown>) {
      return { [tag]: true, kind, props };
    },
    isUiNode(value: unknown) {
      return Boolean(value && typeof value === "object" && (value as any)[tag] === true);
    },
  };

  setPiTui(fake);
  return fake;
}

function productionFiles(dir: string): string[] {
  const out: string[] = [];

  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (SKIP_DIRS.has(entry.name)) continue;

    const full = path.join(dir, entry.name);

    if (entry.isDirectory()) {
      out.push(...productionFiles(full));
    } else if (entry.name.endsWith(".ts") || entry.name.endsWith(".tsx")) {
      out.push(full);
    }
  }

  return out.sort();
}

function constBindings(files: string[]): Map<string, string> {
  const map = new Map<string, string>();
  const rx = /(?:export\s+)?const\s+([A-Z][A-Z0-9_]*)\s*=\s*"(athanor-[a-z0-9-]+)"/g;

  for (const file of files) {
    const src = readFileSync(file, "utf8");

    for (const match of src.matchAll(rx)) map.set(match[1]!, match[2]!);
  }

  // Follow one level of alias (`const SAY = CHAT_SAY_TYPE;`).
  const aliasRx = /(?:export\s+)?const\s+([A-Z][A-Z0-9_]*)\s*=\s*([A-Z][A-Z0-9_]*)\s*;/g;

  for (const file of files) {
    const src = readFileSync(file, "utf8");

    for (const match of src.matchAll(aliasRx)) {
      const target = map.get(match[2]!);

      if (target) map.set(match[1]!, target);
    }
  }

  return map;
}

/**
 * Find every displayed custom message type emitted anywhere in production
 * adapter source. A `customType:` object literal counts as displayed unless its
 * surrounding object sets `display: false`. Helper factories (`attention(...)`)
 * are resolved at their `sendMessage` call sites.
 */
function scanDisplayedRowTypes(root: string): { found: Set<string>; unresolved: string[] } {
  const files = productionFiles(root);
  const constants = constBindings(files);
  const found = new Set<string>();
  const unresolved: string[] = [];

  for (const file of files) {
    const rel = path.relative(root, file);

    if (rel.startsWith(path.join("house-proof", "row-renderers"))) continue;

    const src = readFileSync(file, "utf8");
    // Match object-literal `customType: <expr>` and shorthand `{ customType,`
    // while ignoring TypeScript parameter/type annotations (`customType: string`).
    const literalRx = /(?:\bcustomType\s*:\s*("([^"]+)"|([A-Z][A-Z0-9_]*)|([a-zA-Z_$][a-zA-Z0-9_$]*))|\{\s*(customType)\s*,)/g;

    for (const match of src.matchAll(literalRx)) {
      const start = match.index ?? 0;
      const before = src.slice(Math.max(0, start - 32), start);

      if (/\(\s*$/.test(before) || match[4] === "string" || match[4] === "unknown") continue;

      const snippet = src.slice(Math.max(0, start - 160), Math.min(src.length, start + 1600));

      if (/display\s*:\s*false\b/.test(snippet)) continue;
      if (!/display\s*:/.test(snippet)) continue;

      const stringLiteral = match[2];
      const constName = match[3];
      const ident = match[4] ?? match[5];

      if (stringLiteral) {
        if (stringLiteral.startsWith("athanor-")) found.add(stringLiteral);
        continue;
      }
      if (constName && constants.has(constName)) {
        found.add(constants.get(constName)!);
        continue;
      }
      if (ident === "customType") {
        // Helper parameter (e.g. `function attention(customType, ...)`): resolve
        // its callers in the same file.
        const helperCallRx = /\battention\(\s*([A-Z][A-Z0-9_]*|"athanor-[a-z0-9-]+")/g;
        let matched = false;

        for (const call of src.matchAll(helperCallRx)) {
          const arg = call[1]!;
          const resolved = arg.startsWith("\"") ? arg.slice(1, -1) : constants.get(arg);

          if (resolved) {
            found.add(resolved);
            matched = true;
          }
        }
        if (!matched) unresolved.push(`${rel}: unresolved dynamic customType helper`);
        continue;
      }

      unresolved.push(`${rel}: unresolved displayed customType ${match[1]}`);
    }
  }

  return { found, unresolved };
}

function collectText(node: unknown): string {
  if (!node || typeof node !== "object") return "";

  const { props } = node as FakeNode;
  const parts: string[] = [];

  const addSpans = (spans: unknown) => {
    if (typeof spans === "string") parts.push(spans);
    else if (Array.isArray(spans)) {
      for (const s of spans) {
        if (typeof s === "string") parts.push(s);
        else if (s && typeof s === "object" && typeof (s as any).t === "string") parts.push((s as any).t);
      }
    }
  };

  addSpans(props.head);
  addSpans(props.meta);
  addSpans(props.spans);
  if (typeof props.text === "string") parts.push(props.text);
  if (Array.isArray(props.items)) {
    for (const item of props.items) {
      addSpans(item?.k);
      addSpans(item?.v);
    }
  }
  if (Array.isArray(props.children)) {
    for (const child of props.children) parts.push(collectText(child));
  }

  return parts.join(" ");
}

function collectLinks(node: unknown): string[] {
  if (!node || typeof node !== "object") return [];

  const { props } = node as FakeNode;
  const hrefs: string[] = [];
  const scan = (spans: unknown) => {
    if (!Array.isArray(spans)) return;
    for (const s of spans) {
      if (s && typeof s === "object" && typeof (s as any).href === "string") hrefs.push((s as any).href);
    }
  };

  scan(props.head);
  scan(props.meta);
  scan(props.spans);
  if (Array.isArray(props.items)) {
    for (const item of props.items) {
      scan(item?.k);
      scan(item?.v);
    }
  }
  if (Array.isArray(props.children)) {
    for (const child of props.children) hrefs.push(...collectLinks(child));
  }

  return hrefs;
}

function captureRegisteredRenderers(): Map<string, Function> {
  const registered = new Map<string, Function>();
  const pi = {
    setLabel() {},
    registerMessageRenderer(type: string, fn: Function) {
      registered.set(type, fn);
    },
    registerCommand() {},
    registerTool() {},
    on() {},
    appendEntry() {},
    sendMessage() {},
    events: { on: () => () => {} },
    zod: (() => {
      const chain: any = new Proxy(() => chain, { get: () => chain });
      return chain;
    })(),
  };

  solarisaelHouseProof(pi, null);
  return registered;
}

afterEach(() => resetPiTui());

describe("Athanor row renderers", () => {
  test("every displayed Athanor session row in production source has a registered renderer", () => {
    const { found, unresolved } = scanDisplayedRowTypes(ADAPTER_ROOT);
    const registered = captureRegisteredRenderers();

    expect(unresolved).toEqual([]);
    expect([...found].sort()).toEqual([...DISPLAYED_ROW_TYPES].sort());

    for (const customType of found) {
      expect(registered.has(customType)).toBe(true);
    }
    for (const customType of registered.keys()) {
      expect(found.has(customType)).toBe(true);
    }
  });

  test("compat watch renders as an error card with House title, clickable quest link, and zero raw tags", () => {
    const tui = installFakePiTui();
    const quest = "https://github.com/solarisael/the-athanor/issues/115";
    const originalContent = [
      "<athanor-attention>",
      "The OMP compat watch on athanor-tower is red since 2026-12-10T19:00:00Z. Its last run was at 2026-12-10T20:00:00Z.",
      "OMP 19.5.1 with the adapter at main c1ca2db fails: omp-compat (probe.boat_door_session).",
      `Quest: ${quest}`,
      "This is a notice. It asks for no work in this room, and nobody typed it.",
      "</athanor-attention>",
    ].join("\n");
    const message = {
      customType: WATCH_NOTICE,
      content: originalContent,
      display: true,
      details: { at: "2026-12-10T20:00:00Z", redSince: "2026-12-10T19:00:00Z", quest },
    };

    const collapsed = ROW_RENDERERS[WATCH_NOTICE](message, { expanded: false }) as FakeNode;
    const expanded = ROW_RENDERERS[WATCH_NOTICE](message, { expanded: true }) as FakeNode;

    expect(tui.isUiNode(collapsed)).toBe(true);
    expect(collapsed.kind).toBe("card");
    expect(collapsed.props.tone).toBe("error");
    expect(collapsed.props.status).toBe("error");
    expect(collapsed.props.icon).toBe("shield-alert");
    expect(collapsed.props.collapsed).toBe(true);
    expect(expanded.props.collapsed).toBe(false);

    const renderedText = collectText(collapsed);

    expect(renderedText).toContain("OMP compat watch");
    expect(renderedText).toContain("OMP 19.5.1");
    expect(renderedText).toContain("c1ca2db");
    expect(renderedText).toContain("Quest #115");
    expect(renderedText).not.toContain("<athanor-attention>");
    expect(renderedText).not.toContain("</athanor-attention>");
    expect(renderedText).not.toContain(WATCH_NOTICE);
    expect(collectLinks(collapsed)).toContain(quest);
    // Stored message text for the spirit and Orihon stays byte-identical.
    expect(message.content).toBe(originalContent);
  });

  test("all 8 displayed rows render House titles, tones, icons, and zero raw tags (even from legacy content-only rows)", () => {
    const tui = installFakePiTui();
    const cases: Array<{ type: typeof DISPLAYED_ROW_TYPES[number]; content: string; tone: string; titleContains: string }> = [
      {
        type: WATCH_NOTICE,
        content: "<athanor-attention>\nThe OMP compat watch on tower is red since 2026-12-10T19:00:00Z. Its last run was at 2026-12-10T20:00:00Z.\nOMP 19.5.1 with the adapter at main 1ad0e9f fails: omp-compat (launch).\nNo quest is open for it: GitHub refused the watch.\n</athanor-attention>",
        tone: "error",
        titleContains: "OMP compat watch",
      },
      {
        type: BOAT_REQUEST,
        content: "<athanor-attention>\nSol asked for a handoff.\nCast your paper boat now.\n</athanor-attention>",
        tone: "warning",
        titleContains: "Paper boat before handoff",
      },
      {
        type: AFTER_HANDOFF,
        content: "<athanor-attention>\nThe handoff is done.\n</athanor-attention>",
        tone: "success",
        titleContains: "Handoff complete",
      },
      {
        type: CHAT_SAY_TYPE,
        content: "<athanor-attention>\nChat surface message from Sol (say s-7).\nAnswer normally.\n</athanor-attention>\nHello from chat!",
        tone: "user",
        titleContains: "Sol · Chat surface",
      },
      {
        type: HALLWAY_KNOCK_TYPE,
        content: "<athanor-attention>\nHallway Knock:\n- hallway: guild-hall\n- thread: release\n- message: 14\n- knock: k-9\n- from room: kodo\n- exchange turn: 1/2\n</athanor-attention>",
        tone: "accent",
        titleContains: "Hallway Knock · from kodo",
      },
      {
        type: CONTINUATION_TYPE,
        content: "<athanor-attention>\nYou restarted yourself (mode resume, intent i-1).\nReason given: verify deploy\n</athanor-attention>",
        tone: "info",
        titleContains: "Restart continuation",
      },
      {
        type: WORKER_NOTICE_MESSAGE,
        content: "Worker Neon (book b-1, instance i-2) retired with an INCOMPLETE handoff (native status aborted).\nA successor is refused.",
        tone: "warning",
        titleContains: "Worker retired · Neon",
      },
      {
        type: MODE_DOOR_TYPE,
        content: "Work mode. Before the first edit: query the coding lessons.",
        tone: "info",
        titleContains: "Recall mode: work",
      },
    ];

    for (const item of cases) {
      const original = item.content;
      const message = { customType: item.type, content: original, display: true };
      const node = ROW_RENDERERS[item.type](message, { expanded: false }) as FakeNode;

      expect(tui.isUiNode(node)).toBe(true);
      expect(node.kind).toBe("card");
      expect(node.props.tone).toBe(item.tone);
      expect(typeof node.props.icon).toBe("string");

      const text = collectText(node);

      expect(text).toContain(item.titleContains);
      expect(text).not.toContain("<athanor-attention>");
      expect(text).not.toContain("</athanor-attention>");
      expect(text).not.toContain(item.type);
      expect(message.content).toBe(original);
    }
  });

  test("chat say hides the routing preamble and shows only the operator words", () => {
    installFakePiTui();
    const message = {
      customType: CHAT_SAY_TYPE,
      content: "<athanor-attention>\nChat surface message from Sol (say say-1).\nAnswer as the room's normal turn.\n</athanor-attention>\nDid the build turn green?",
      display: true,
      details: { sayId: "say-1", sequence: 12, authorName: "Sol" },
    };
    const node = ROW_RENDERERS[CHAT_SAY_TYPE](message, { expanded: false }) as FakeNode;
    const text = collectText(node);

    expect(text).toContain("Did the build turn green?");
    expect(text).not.toContain("Answer as the room's normal turn");
    expect(text).not.toContain("Chat surface message from");
  });

  test("worker notice distinguishes complete handoff, incomplete handoff, and settlement failure", () => {
    installFakePiTui();
    const complete = ROW_RENDERERS[WORKER_NOTICE_MESSAGE]({
      customType: WORKER_NOTICE_MESSAGE,
      content: "Worker A (book b, instance i) retired with a complete handoff (native status completed).",
      details: { kind: "retired_complete", agent: "A", bookId: "b", instanceId: "i", nativeStatus: "completed" },
    }, { expanded: false }) as FakeNode;
    const failed = ROW_RENDERERS[WORKER_NOTICE_MESSAGE]({
      customType: WORKER_NOTICE_MESSAGE,
      content: "Worker lifecycle settlement for book b, instance i (native status failed) failed: Host unreachable.",
      details: { kind: "settlement_failed", bookId: "b", instanceId: "i", nativeStatus: "failed", error: "Host unreachable" },
    }, { expanded: false }) as FakeNode;

    expect(complete.props.tone).toBe("info");
    expect(complete.props.status).toBe("done");
    expect(failed.props.tone).toBe("error");
    expect(failed.props.status).toBe("error");
  });

  test("without bundled pi-tui, renderers fall back to clean bordered rows with zero raw tags", () => {
    resetPiTui();
    const fallback = ROW_RENDERERS[WATCH_NOTICE]({
      customType: WATCH_NOTICE,
      content: "<athanor-attention>\nThe OMP compat watch on tower is red since 2026-12-10T19:00:00Z. Its last run was at 2026-12-10T20:00:00Z.\nOMP 19.5.1 with the adapter at main 1ad0e9f fails: omp-compat (launch).\n</athanor-attention>",
      display: true,
    }, { expanded: false }) as { render(width: number): string[] };

    expect(typeof fallback.render).toBe("function");

    const lines = fallback.render(96);
    const joined = lines.join("\n");

    expect(joined).toContain("OMP compat watch");
    expect(joined).not.toContain("<athanor-attention>");
    expect(joined).not.toContain(WATCH_NOTICE);
    expect(renderActivityWidget("Kodo", ["3 guards"], [])).toBeNull();
  });

  test("registerRowRenderers injects provided pi-tui and renders the native activity widget", async () => {
    const tui = installFakePiTui();
    resetPiTui();
    const registered = new Set<string>();

    await registerRowRenderers(
      { registerMessageRenderer: (type: string) => registered.add(type) },
      { jsx: (kind: string, props: Record<string, unknown>) => ({ kind, props, isFake: true }) },
    );

    expect([...registered].sort()).toEqual([...DISPLAYED_ROW_TYPES].sort());

    const widget = renderActivityWidget("Kodo", ["2 native lesson guards"], ["context rebuilt"]) as FakeNode;

    expect(widget.kind).toBe("col");
    expect(collectText(widget)).toContain("The Athanor · Kodo");
    expect(collectText(widget)).toContain("context rebuilt");
    expect(tui).toBeDefined();
  });
});
