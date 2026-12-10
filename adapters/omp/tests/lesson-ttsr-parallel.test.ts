import { expect, test } from "bun:test";
import { randomUUID } from "node:crypto";
import { TtsrManager } from "@oh-my-pi/pi-coding-agent/export/ttsr";
import { blockLessonRefusal, installLessonTtsrBridge, syncLessonTtsr } from "../house-proof/lesson-ttsr.ts";
import type { NativeLessonPlan } from "../house-proof/context.ts";

// Since OMP 19.4.2 sibling tool calls may overlap. Every guard check in one session
// shares one TtsrManager across the AST await, and each call's finally clears every
// buffer. These cases prove each call still gets its own verdict.

const SOURCE = { provider: "athanor-lessons", providerName: "The Athanor", level: "native" };

const emptyCatch = {
  name: "athanor-coding-389-native",
  path: "athanor://lessons/coding/389",
  content: "Do not discard a caught failure.",
  description: "No empty catch",
  astCondition: ["try { $$$BODY } catch ($ERR) { }"],
  scope: ["tool:edit", "tool:write"],
  interruptMode: "always",
  _source: { ...SOURCE, path: "athanor://lessons/coding/389" },
};

const hoistedVar = {
  name: "athanor-coding-395-native",
  path: "athanor://lessons/coding/395",
  content: "var is hoisted state.",
  description: "No var",
  condition: ["(?m)^\\s*var\\s+\\w+\\s*="],
  scope: ["tool:edit", "tool:write"],
  interruptMode: "always",
  _source: { ...SOURCE, path: "athanor://lessons/coding/395" },
};

const plan: NativeLessonPlan = {
  token: "parallel-plan",
  requiresCredential: false,
  turnId: "turn",
  warnings: [],
  rules: [{ block: true, rule: emptyCatch }, { block: true, rule: hoistedVar }],
};

const SWALLOWED = "try {\n  run();\n} catch (error) { }\n";
const HOISTED = "var count = 0;\n";
const CLEAN = "const count = 0;\ntry {\n  run();\n} catch (error) {\n  report(error);\n}\n";

// The real OMP manager, traced. The guard builds its own instance from the session
// manager's constructor, so the trace sees the guard's calls.
type Trace = { events: string[]; holds: Map<string, Promise<void>> };

function tracedManager(trace: Trace) {
  class TracedTtsr extends TtsrManager {
    override async checkAstSnapshot(snapshot: string, context: any) {
      // Labelled by the written path, not the stream key, so a key regression stays traceable.
      const call = String(context.filePaths?.[0]);
      trace.events.push(`enter ${call}`);
      await trace.holds.get(call);
      const rules = await super.checkAstSnapshot(snapshot, context);
      trace.events.push(`exit ${call}`);
      return rules;
    }
    override resetBuffer() {
      trace.events.push("reset");
      super.resetBuffer();
    }
  }
  return new TracedTtsr({ enabled: true, repeatMode: "once" });
}

function guardedSession() {
  const id = randomUUID();
  const trace: Trace = { events: [], holds: new Map() };
  class AgentSession {
    sessionManager = { getSessionId: () => id };
    ttsrManager = tracedManager(trace);
    agent = { state: { tools: [{ name: "write", matcherDigest: (args: any) => args.content }] } };
    getContextUsage() { return {}; }
  }
  expect(installLessonTtsrBridge({ pi: { AgentSession } })).toBeNull();
  const ctx = new AgentSession();
  expect(syncLessonTtsr({ ctx, plan }).warnings).toEqual([]);
  const attempt = (toolCallId: string, path: string, content: string) =>
    blockLessonRefusal({ toolName: "write", toolCallId, input: { path, content } }, ctx);
  return { trace, attempt };
}

// The lesson paths a refusal names, or null when the call is allowed.
function refusedBy(verdict: { reason: string } | undefined): string[] | null {
  if (!verdict) return null;
  return [...verdict.reason.matchAll(/athanor:\/\/lessons\/coding\/\d+/g)].map((match) => match[0]).sort();
}

// Without this the cases could pass on serial execution and prove nothing about overlap.
function expectOverlap(events: string[], first: string, second: string) {
  expect(events.indexOf(`enter ${second}`)).toBeGreaterThan(-1);
  expect(events.indexOf(`enter ${second}`)).toBeLessThan(events.indexOf(`exit ${first}`));
}

const CASES: Array<[string, string, string, string[] | null, string[] | null]> = [
  ["AST violation beside a clean write", SWALLOWED, CLEAN, ["athanor://lessons/coding/389"], null],
  ["clean write beside an AST violation", CLEAN, SWALLOWED, null, ["athanor://lessons/coding/389"]],
  ["regex violation beside a clean write", HOISTED, CLEAN, ["athanor://lessons/coding/395"], null],
  ["clean write beside a regex violation", CLEAN, HOISTED, null, ["athanor://lessons/coding/395"]],
  ["regex violation beside a different AST violation", HOISTED, SWALLOWED, ["athanor://lessons/coding/395"], ["athanor://lessons/coding/389"]],
  ["AST violation beside a different regex violation", SWALLOWED, HOISTED, ["athanor://lessons/coding/389"], ["athanor://lessons/coding/395"]],
];

// Kills: a verdict accumulator shared across calls (the clean call refused, or a
// violating call naming its sibling's rule).
for (const [name, first, second, firstRefusal, secondRefusal] of CASES) {
  test(`overlapping writes keep their own verdicts: ${name}`, async () => {
    const { trace, attempt } = guardedSession();
    const [a, b] = await Promise.all([attempt("call-a", "a.ts", first), attempt("call-b", "b.ts", second)]);
    expectOverlap(trace.events, "a.ts", "b.ts");
    expect(refusedBy(a)).toEqual(firstRefusal);
    expect(refusedBy(b)).toEqual(secondRefusal);
  });
}

// Kills: a guard stream key shared across calls. The second call then finds the first
// call's identical snapshot in the AST throttle and skips the matcher, so the same
// empty catch written to two files in one reply lands once on disk.
test("two overlapping writes of the same violation are both refused", async () => {
  const { trace, attempt } = guardedSession();
  const [a, b] = await Promise.all([attempt("call-a", "a.ts", SWALLOWED), attempt("call-b", "b.ts", SWALLOWED)]);
  expectOverlap(trace.events, "a.ts", "b.ts");
  expect(refusedBy(a)).toEqual(["athanor://lessons/coding/389"]);
  expect(refusedBy(b)).toEqual(["athanor://lessons/coding/389"]);
});

// The exact interleaving in question, forced: call A has run its regex check and is
// suspended before its AST check while call B runs to the end and clears every buffer.
test("a sibling's buffer reset in mid-call costs neither violation", async () => {
  for (const content of [HOISTED, SWALLOWED]) {
    const { trace, attempt } = guardedSession();
    let release!: () => void;
    trace.holds.set("a.ts", new Promise<void>((resolve) => { release = resolve; }));
    const a = attempt("call-a", "a.ts", content);
    expect(await attempt("call-b", "b.ts", CLEAN)).toBeUndefined();
    release();
    const verdict = await a;
    // replaceRules resets once while the guard is armed; the calls start after it.
    const calls = trace.events.slice(trace.events.indexOf("enter a.ts"));
    expect(calls).toEqual(["enter a.ts", "enter b.ts", "exit b.ts", "reset", "exit a.ts", "reset"]);
    expect(refusedBy(verdict)).toEqual([content === HOISTED ? "athanor://lessons/coding/395" : "athanor://lessons/coding/389"]);
  }
});
