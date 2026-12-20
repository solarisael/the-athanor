// OMP extension loaded only by compat/omp-compat.ts. It asks OMP for its
// compaction threshold through the production reader, checks the session parts
// the boat door and the session exit use, drives the DEV lesson bridge against
// the live AgentSession OMP hands every extension through `pi.pi`, asks the
// block guard about a write, then writes one receipt. It never calls a provider
// or the Host.
import { renameSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { ompCompactionThreshold, type NativeLessonPlan } from "../house-proof/context.ts";
import {
  blockLessonRefusal,
  capturedAgentSession,
  contextLessonManagerAvailable,
  installLessonTtsrBridge,
  syncLessonTtsr,
} from "../house-proof/lesson-ttsr.ts";
import { registerSolarisaelTools } from "../house-proof/tools.ts";
import {
  DISPLAYED_ROW_TYPES,
  registerRowRenderers,
  ROW_RENDERERS,
} from "../house-proof/row-renderers/index.ts";

const MARKER = "OMP_AUDIT_MARKER";
const NATIVE = "omp-compat-native";
const ACTIVE = "omp-compat-active";
const INACTIVE = "omp-compat-inactive";
const FRESH = "omp-compat-fresh";
const BLOCK = "omp-compat-block";

// Every check is named up front; one not reached stays failed, never absent.
const CHECKS = [
  "compaction_settings",
  "api_surface", "bridge_install", "baseline_capture", "boat_door_session", "session_dispose", "subagent_channels", "rule_setup",
  "raw_control_delta", "raw_control_snapshot", "raw_control_ast",
  "delta_filter", "snapshot_filter", "ast_filter",
  "refresh_rebuild", "refresh_resync_delta", "refresh_resync_snapshot", "refresh_resync_ast",
  "new_session_id", "new_session_sync", "new_session_delta", "new_session_snapshot", "new_session_ast",
  "block_guard_parts", "block_guard_refusal", "block_guard_clean",
  "foreign_cwd_house_tools", "foreign_cwd_local_control",
  "message_renderers",
] as const;
type CheckName = typeof CHECKS[number];
type Check = { name: CheckName; ok: boolean; detail: string };

function rule(name: string, provider: string): Record<string, unknown> {
  return {
    name,
    path: `audit://${name}`,
    content: `OMP compatibility probe rule ${name}.`,
    description: name,
    condition: [MARKER],
    astCondition: ["console.log($A)"],
    scope: ["text", "tool:write"],
    _source: { provider, providerName: provider, path: `audit://${name}`, level: "native" },
  };
}

function plan(names: string[], blocked: string[] = []): NativeLessonPlan {
  const lesson = (block: boolean) => (name: string) => ({ rule: rule(name, "athanor-lessons"), block });

  return {
    token: "omp-compat", requiresCredential: false, turnId: "omp-compat", warnings: [],
    rules: [...names.map(lesson(false)), ...blocked.map(lesson(true))],
  };
}

const IDLE_WAIT_MS = 5_000;

async function idleWaitMs(session: any): Promise<number> {
  const started = performance.now();
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Error(`session.waitForIdle() did not resolve in ${IDLE_WAIT_MS} ms on an idle session`)), IDLE_WAIT_MS);
  });

  try {
    await Promise.race([session.waitForIdle(), late]);
  } finally {
    clearTimeout(timer);
  }

  return performance.now() - started;
}

let stream = 0;
const textContext = () => ({ source: "text", streamKey: `omp-compat-${++stream}` });
const toolContext = () => ({ source: "tool", toolName: "write", filePaths: ["probe.ts"], streamKey: `omp-compat-${++stream}` });
const TEXT = `before ${MARKER} after`;
const SOURCE = `console.log("${MARKER}");\n`;

type Surface = "delta" | "snapshot" | "ast";

async function fired(manager: any, surface: Surface, raw = false): Promise<string[]> {
  const target = raw ? manager.constructor.prototype : manager;
  let rules: unknown;
  if (surface === "delta") rules = target.checkDelta.call(manager, TEXT, textContext(), { final: true });
  else if (surface === "snapshot") rules = target.checkSnapshot.call(manager, TEXT, toolContext(), { final: true });
  else rules = await target.checkAstSnapshot.call(manager, SOURCE, toolContext());
  if (!Array.isArray(rules)) throw new Error(`${surface} returned ${typeof rules}, not a rule list`);
  return rules.map((entry: any) => String(entry?.name)).sort();
}

function expectNames(names: string[], include: string[], exclude: string[]): string {
  const missing = include.filter((name) => !names.includes(name));
  const leaked = exclude.filter((name) => names.includes(name));
  const seen = `fired [${names.join(", ")}]`;
  if (missing.length || leaked.length) {
    throw new Error(`${seen}; missing [${missing.join(", ")}]; must not fire [${leaked.join(", ")}]`);
  }
  return seen;
}

async function probe(pi: any, ctx: any, installWarning: string | null): Promise<{ version: string | null; checks: Check[] }> {
  const results = new Map<CheckName, Check>(CHECKS.map((name) => [name, { name, ok: false, detail: "not reached: an earlier check failed" }]));
  const run = async (name: CheckName, body: () => string | Promise<string>) => {
    try {
      results.set(name, { name, ok: true, detail: await body() });
      return true;
    } catch (error) {
      results.set(name, { name, ok: false, detail: error instanceof Error ? error.message : String(error) });
      return false;
    }
  };
  const version = typeof pi?.pi?.VERSION === "string" ? pi.pi.VERSION : null;
  const finish = () => ({ version, checks: CHECKS.map((name) => results.get(name)!) });

  // Ask OMP exactly as index.ts does; the runner's config.yml sets the threshold.
  // The context hook pays this call on every model request, so the detail carries its time.
  await run("compaction_settings", async () => {
    const expected = Number(process.env.ATHANOR_OMP_COMPAT_THRESHOLD_TOKENS);
    if (!Number.isFinite(expected)) throw new Error("ATHANOR_OMP_COMPAT_THRESHOLD_TOKENS is not set by the runner");
    if (typeof ctx?.getContextBreakdown !== "function") {
      throw new Error(`ctx.getContextBreakdown is ${typeof ctx?.getContextBreakdown}`);
    }

    const started = performance.now();
    const threshold = await ompCompactionThreshold(ctx);
    const ms = performance.now() - started;

    if (threshold !== expected) throw new Error(`OMP reported thresholdTokens ${threshold}; expected ${expected} (${ms.toFixed(2)} ms)`);
    return `getContextBreakdown().thresholdTokens = ${threshold} in ${ms.toFixed(2)} ms`;
  });

  const AgentSession = pi?.pi?.AgentSession;
  let refreshPromptMethod: "proposeHeadRefresh" | "refreshBaseSystemPrompt" | null = null;
  if (!await run("api_surface", () => {
    if (!version) throw new Error("pi.pi.VERSION is unavailable");
    if (typeof AgentSession !== "function") throw new Error("pi.pi.AgentSession is unavailable");
    for (const method of ["getContextUsage", "newSession"]) {
      if (typeof AgentSession.prototype[method] !== "function") throw new Error(`AgentSession.${method} is unavailable`);
    }
    if (typeof AgentSession.prototype.proposeHeadRefresh === "function") refreshPromptMethod = "proposeHeadRefresh";
    else if (typeof AgentSession.prototype.refreshBaseSystemPrompt === "function") refreshPromptMethod = "refreshBaseSystemPrompt";
    else throw new Error("AgentSession.proposeHeadRefresh / refreshBaseSystemPrompt is unavailable");
    if (typeof ctx?.sessionManager?.getSessionId !== "function") throw new Error("ctx.sessionManager.getSessionId is unavailable");
    return `OMP ${version} (${refreshPromptMethod})`;
  })) return finish();

  if (!await run("bridge_install", () => {
    if (installWarning) throw new Error(installWarning);
    return "installLessonTtsrBridge accepted pi.pi.AgentSession";
  })) return finish();

  let session: any;
  let manager: any;
  if (!await run("baseline_capture", () => {
    if (!contextLessonManagerAvailable(ctx)) throw new Error("the bridge did not capture this session through getContextUsage");
    const id = String(ctx.sessionManager.getSessionId());
    session = capturedAgentSession(id);
    if (!(session instanceof AgentSession)) throw new Error("the captured session is not an instance of pi.pi.AgentSession");
    manager = session.ttsrManager;
    for (const method of ["addRule", "getRules", "checkDelta", "checkSnapshot", "checkAstSnapshot"]) {
      if (typeof manager?.[method] !== "function") throw new Error(`session.ttsrManager.${method} is unavailable`);
    }
    return `captured live AgentSession ${id}`;
  })) return finish();

  // What house-proof/boat-door.ts reaches on the captured session. waitForIdle
  // answers here, on an idle session. compact is presence and type only: a real
  // handoff needs a provider, and this probe never calls one.
  await run("boat_door_session", async () => {
    const parts: Array<[name: string, expected: string, value: unknown]> = [
      ["compact", "function", session.compact],
      ["waitForIdle", "function", session.waitForIdle],
      ["agent.abort", "function", session.agent?.abort],
      ["isStreaming", "boolean", session.isStreaming],
      ["isCompacting", "boolean", session.isCompacting],
    ];
    const wrong = parts.filter(([, expected, value]) => typeof value !== expected);

    if (wrong.length > 0) {
      throw new Error(wrong.map(([name, expected, value]) => `session.${name} is ${typeof value}, not ${expected}`).join("; "));
    }

    const waited = await idleWaitMs(session);
    return `session has ${parts.map(([name]) => name).join(", ")}; waitForIdle resolved in ${waited.toFixed(2)} ms`;
  });

  // What house-proof/session.ts calls before a Host-driven exit. Presence and
  // type only: a call ends the session this probe runs in.
  await run("session_dispose", () => {
    if (typeof session.dispose !== "function") throw new Error(`session.dispose is ${typeof session.dispose}, not function`);
    return "session has dispose";
  });

  // The worker book listens on these two channels of the documented pi.events
  // bus (index.ts, house-proof/worker-lifecycle.ts). OMP exports the names it
  // emits on. A real frame needs a subagent, and a subagent needs a provider.
  await run("subagent_channels", () => {
    if (typeof pi?.events?.on !== "function") throw new Error(`pi.events.on is ${typeof pi?.events?.on}, not function`);

    const channels: Array<[constant: string, listened: string]> = [
      ["TASK_SUBAGENT_LIFECYCLE_CHANNEL", "task:subagent:lifecycle"],
      ["TASK_SUBAGENT_PROGRESS_CHANNEL", "task:subagent:progress"],
    ];
    const moved = channels.filter(([constant, listened]) => pi.pi?.[constant] !== listened);

    if (moved.length > 0) {
      throw new Error(moved.map(([constant, listened]) => `pi.pi.${constant} is ${JSON.stringify(pi.pi?.[constant])}; the adapter listens on ${listened}`).join("; "));
    }

    return `OMP emits on ${channels.map(([, listened]) => listened).join(" and ")}`;
  });

  if (!await run("rule_setup", () => {
    if (!manager.addRule(rule(NATIVE, "native"))) throw new Error("OMP rejected the native rule; TTSR may be disabled");
    const both = syncLessonTtsr({ ctx, plan: plan([ACTIVE, INACTIVE]) });
    if (both.warnings.length || both.active !== 2) throw new Error(`sync of two rules returned ${JSON.stringify(both)}`);
    const one = syncLessonTtsr({ ctx, plan: plan([ACTIVE]) });
    if (one.warnings.length || one.active !== 1) throw new Error(`sync of one rule returned ${JSON.stringify(one)}`);
    const registered = manager.getRules().map((entry: any) => entry.name).sort();
    return `registered [${registered.join(", ")}]`;
  })) return finish();

  // The prototype call skips the bridge filter: it proves the inactive rule is
  // registered and would fire, so its absence below is filtering, not a miss.
  const all = [NATIVE, ACTIVE, INACTIVE];
  await run("raw_control_delta", async () => expectNames(await fired(manager, "delta", true), all, []));
  await run("raw_control_snapshot", async () => expectNames(await fired(manager, "snapshot", true), all, []));
  await run("raw_control_ast", async () => expectNames(await fired(manager, "ast", true), all, []));
  await run("delta_filter", async () => expectNames(await fired(manager, "delta"), [NATIVE, ACTIVE], [INACTIVE]));
  await run("snapshot_filter", async () => expectNames(await fired(manager, "snapshot"), [NATIVE, ACTIVE], [INACTIVE]));
  await run("ast_filter", async () => expectNames(await fired(manager, "ast"), [NATIVE, ACTIVE], [INACTIVE]));

  // OMP rebuilds its rule set here; the next sync must put the active lesson back.
  let resync = "";
  if (!await run("refresh_rebuild", async () => {
    await session[refreshPromptMethod!]();
    const synced = syncLessonTtsr({ ctx, plan: plan([ACTIVE]) });
    resync = JSON.stringify(synced);
    if (synced.warnings.length || synced.active !== 1 || synced.added !== 1) throw new Error(`refresh sync returned ${resync}`);
    return resync;
  })) return finish();
  const afterRefresh = (surface: Surface) => async () => `${expectNames(await fired(manager, surface), [ACTIVE], [INACTIVE])}; sync ${resync}`;
  await run("refresh_resync_delta", afterRefresh("delta"));
  await run("refresh_resync_snapshot", afterRefresh("snapshot"));
  await run("refresh_resync_ast", afterRefresh("ast"));

  const previousId = String(ctx.sessionManager.getSessionId());
  if (!await run("new_session_id", async () => {
    if (!(await session.newSession())) throw new Error("session.newSession() was cancelled");
    const nextId = String(ctx.sessionManager.getSessionId());
    if (nextId === previousId) throw new Error(`ctx.sessionManager still reports ${previousId}`);
    const same = session.ttsrManager === manager;
    manager = session.ttsrManager;
    return `${previousId} -> ${nextId}; ${same ? "same" : "replaced"} TTSR manager`;
  })) return finish();

  let freshSync = "";
  if (!await run("new_session_sync", () => {
    const synced = syncLessonTtsr({ ctx, plan: plan([ACTIVE, FRESH]) });
    freshSync = JSON.stringify(synced);
    if (synced.warnings.length || synced.active !== 2) throw new Error(`new session sync returned ${freshSync}`);
    return freshSync;
  })) return finish();
  const afterNew = (surface: Surface) => async () => `${expectNames(await fired(manager, surface), [ACTIVE, FRESH], [INACTIVE])}; sync ${freshSync}`;
  await run("new_session_delta", afterNew("delta"));
  await run("new_session_snapshot", afterNew("snapshot"));
  await run("new_session_ast", afterNew("ast"));

  // The block guard is the one lesson guard at the keystroke. syncLessonTtsr
  // arms a second OMP manager with the block rules, and blockLessonRefusal asks
  // it about the digest of OMP's own write tool, as the tool_call hook does.
  await run("block_guard_parts", () => {
    const prototype = manager.constructor?.prototype;
    for (const method of ["replaceRules", "checkSnapshot", "checkAstSnapshot", "resetBuffer"]) {
      if (typeof prototype?.[method] !== "function") throw new Error(`TTSR manager ${method} is ${typeof prototype?.[method]}, not function`);
    }

    const tools: any[] = session.agent?.state?.tools;
    if (!Array.isArray(tools)) throw new Error(`session.agent.state.tools is ${typeof tools}, not a list`);

    const matchers = (name: string) => {
      const tool = tools.find((candidate) => candidate?.name === name);
      const found = ["matcherEntries", "matcherDigest", "matcherPaths"].filter((method) => typeof tool?.[method] === "function");
      if (!found.includes("matcherEntries") && !found.includes("matcherDigest")) {
        throw new Error(`the ${name} tool ${tool ? "has neither matcherEntries nor matcherDigest" : `is not among ${tools.length} tools`}`);
      }
      return `${name} has ${found.join(", ")}`;
    };

    return `${tools.length} tools; ${matchers("write")}; ${matchers("edit")}`;
  });

  const write = (toolCallId: string, content: string) =>
    blockLessonRefusal({ toolName: "write", toolCallId, input: { path: "probe.ts", content } }, ctx);
  const refused = await run("block_guard_refusal", async () => {
    const synced = syncLessonTtsr({ ctx, plan: plan([ACTIVE, FRESH], [BLOCK]) });
    if (synced.warnings.length) throw new Error(`sync with one block rule returned ${JSON.stringify(synced)}`);

    const refusal = await write("omp-compat-block", SOURCE);
    if (refusal?.block !== true || !refusal.reason.includes(`audit://${BLOCK}`)) {
      throw new Error(`a write of the marker was not refused by ${BLOCK}: ${JSON.stringify(refusal ?? null)}`);
    }
    if (refusal.reason.includes(`audit://${ACTIVE}`)) throw new Error(`a rule without block refused the write: ${refusal.reason}`);

    return `a write of the marker is refused by ${BLOCK} only`;
  });
  // A guard that is not armed also passes a clean write, so this check needs the refusal first.
  if (refused) {
    await run("block_guard_clean", async () => {
      const refusal = await write("omp-compat-clean", "export const quiet = 1;\n");
      if (refusal) throw new Error(`a write without the marker was refused: ${refusal.reason}`);

      return "a write without the marker passes";
    });
  }

  const bash = (session.agent?.state?.tools ?? []).find((candidate: any) => candidate?.name === "bash");
  const foreignDir = dirname(process.cwd());
  const runForeignBash = async (id: string, command: string): Promise<string> => {
    if (typeof bash?.execute !== "function") throw new Error("bash tool is unavailable on live AgentSession");

    const result = await bash.execute(id, { command: `cd ${JSON.stringify(foreignDir)} && ${command}` });

    return (result?.content ?? []).map((block: any) => (block?.type === "text" ? String(block.text ?? "") : "")).join("\n").trim();
  };

  await run("foreign_cwd_house_tools", async () => {
    const cases: Array<[string, string]> = [
      ["remember", "remember \"probe\" \"probe\" --kind project-lesson"],
      ["remember_rel", "remember \"probe\" \"probe\" --kind project-lesson --sourceMemoryPath memory/probe.md"],
      ["anamnesis_write", "anamnesis_write --operation add --title probe"],
      ["anamnesis_write_rel", "anamnesis_write --operation add --title probe --sourcePaths memory/probe.md"],
      ["home_resources", "home_resources --action read"],
      ["home_resources_rel", "home_resources --action read --path notes/probe.md"],
      ["home_resource_write", "home_resource_write --path notes/probe.md --text probe --expectedRevision null"],
      ["canon_write", "canon_write --name probe --kind probe --summary probe"],
    ];

    for (const [label, command] of cases) {
      const output = await runForeignBash(`omp-compat-foreign-${label}`, command);

      if (output.includes("would resolve against the session directory")) {
        throw new Error(`${label} was refused by OMP foreign-cwd guard: ${output}`);
      }
      if (!output.includes("\"code\": \"no_home_attached\"")) {
        throw new Error(`${label} did not reach House tool execution: ${output}`);
      }
    }

    return `${cases.length} House tool invocations passed OMP foreign-cwd guard and reached execute()`;
  });

  await run("foreign_cwd_local_control", async () => {
    const omitted = await runForeignBash("omp-compat-local-omitted", "omp_compat_local_path");
    const relative = await runForeignBash("omp-compat-local-relative", "omp_compat_local_path --filePath rel/probe.txt");

    if (!omitted.includes("would resolve against the session directory")) {
      throw new Error(`control tool (omitted) was not refused by OMP foreign-cwd guard: ${omitted}`);
    }
    if (!relative.includes("would resolve against the session directory")) {
      throw new Error(`control tool (relative) was not refused by OMP foreign-cwd guard: ${relative}`);
    }

    return "control tool with a real local filePath still refuses from foreign cwd (omitted and relative)";
  });

  // Every displayed Athanor row registers a custom renderer returning a real
  // pi-tui node (`isUiNode === true`) so Tern renders cards natively.
  await run("message_renderers", async () => {
    if (typeof pi?.registerMessageRenderer !== "function") {
      throw new Error(`pi.registerMessageRenderer is ${typeof pi?.registerMessageRenderer}, not function`);
    }

    const tui = await registerRowRenderers(pi);

    if (!tui?.jsx || typeof tui.isUiNode !== "function") {
      throw new Error("bundled @oh-my-pi/pi-tui with jsx and isUiNode is unavailable");
    }

    for (const customType of DISPLAYED_ROW_TYPES) {
      const sample = { customType, content: "<athanor-attention>\ncompat probe\n</athanor-attention>", display: true, details: {} };

      for (const expanded of [false, true]) {
        const node = ROW_RENDERERS[customType](sample, { expanded });

        if (!tui.isUiNode(node)) {
          throw new Error(`${customType} (expanded=${expanded}) did not return a pi-tui UiNode`);
        }
      }
    }

    return `${DISPLAYED_ROW_TYPES.length} Athanor row renderers registered and emitted valid pi-tui nodes`;
  });

  return finish();
}

function writeReceipt(body: Record<string, unknown>): void {
  const target = process.env.ATHANOR_OMP_COMPAT_RECEIPT;
  if (!target) return;
  const pending = `${target}.partial`;
  writeFileSync(pending, JSON.stringify(body));
  renameSync(pending, target);
}

export default function ompCompatProbe(pi: any) {
  const nonce = process.env.ATHANOR_OMP_COMPAT_NONCE ?? null;
  const installWarning = installLessonTtsrBridge(pi);
  registerSolarisaelTools(pi, { version: "omp-compat" });
  pi.registerTool({
    name: "omp_compat_local_path",
    label: "OMP Compat Local Path Control",
    description: "Control tool with a real local path parameter.",
    parameters: pi.zod.object({
      filePath: pi.zod.string().optional().describe("Real local file path."),
    }),
    async execute() {
      return { content: [{ type: "text", text: "REACHED_LOCAL_CONTROL" }] };
    },
  });
  let started = false;
  pi.on("session_start", (_event: unknown, ctx: any) => {
    if (started) return;
    started = true;
    // Run outside the session_start callback: newSession re-enters the extension runner.
    setTimeout(() => {
      probe(pi, ctx, installWarning)
        .then((result) => writeReceipt({ nonce, ...result }))
        .catch((error) => writeReceipt({ nonce, version: null, checks: [], fatal: error instanceof Error ? error.stack ?? error.message : String(error) }));
    }, 0);
  });
}
