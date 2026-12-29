import type { ExtensionAPI, ExtensionContext } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import { z } from "zod/v4";
import { catalog } from "../core/src/catalog.ts";
import { orihonMode } from "../core/src/inputs.ts";
import { redact } from "../core/src/turns.ts";
import { registerCommands } from "./commands.ts";
import { registerGate } from "./gate.ts";
import { archiveTurn, chooseMode, foldContext, refreshFold, turnEntry } from "./orihon.ts";
import { Pipeline, type Stage } from "./pipeline.ts";
import { distinctPresence } from "./presence.ts";
import { reminderMessage } from "./reminder.ts";
import { execution, Session } from "./session.ts";
import { discoverSkills, type SkillHints } from "./skills.ts";
import { StructureGuard } from "./structure.ts";
import { TaskBook } from "./task-book.ts";
import { finalAnswer, showStatus } from "./transcript.ts";

const tools = catalog.filter(tool => tool.surfaces.omp);
const orihonChoices: readonly string[] = ["status", ...orihonMode.options];

export default function athanor(pi: ExtensionAPI) {
  const pipeline = new Pipeline();
  let session: Session | undefined;
  let skills: SkillHints;
  let structure: StructureGuard;
  let detached = false;
  let knownRooms: string[] = [];

  function active() {
    if (detached) throw new Error("Athanor is detached; run /spirit <room> to attach");
    if (!session) throw new Error("Athanor is not configured");

    return session;
  }

  function detach(ctx: ExtensionContext) {
    session?.close();
    session = undefined;
    detached = true;
    showStatus(ctx, { state: "Idle" });
  }

  async function attach(room: string, ctx: ExtensionContext) {
    const candidate = new Session(room);
    try {
      await candidate.request("orihon_status", {});
    } catch (error) {
      candidate.client.close();
      throw error;
    }
    session?.close();
    session = candidate;
    detached = false;
    await select(candidate, ctx);
    return candidate;
  }

  // Ambient hooks must not block an ordinary OMP turn. Explicit tools below
  // reject instead: a missing Host receipt is never a successful write.
  async function hook<T>(stage: Stage, ctx: ExtensionContext, action: () => T | Promise<T>, name: string = stage) {
    try {
      return await pipeline.run(stage, action);
    } catch {
      ctx.ui.notify(`Athanor: ${name} unavailable`, "warning");
    }
  }

  async function select(current: Session, ctx: ExtensionContext, inherited = false) {
    current.startedAt = new Date().toISOString();
    structure = new StructureGuard();
    current.restoreLessons(ctx);
    skills = undefined;
    skills = await discoverSkills(ctx, pi, current.hints);
    current.fold = undefined;
    current.context = { state: "Idle" };
    showStatus(ctx, current.context);
    if (ctx.agent.kind === "sub") {
      current.task?.close();
      current.task = new TaskBook(current, ctx, mark => pi.appendEntry(turnEntry, mark));
      await current.task.start();
    } else {
      // A fork can end at a parent's answer, just before its archive mark.
      if (inherited) pi.appendEntry(turnEntry, { room: current.config.room });
      // A resumed session also missed what the others said since its own last turn.
      current.opened = undefined;
      await current.request("orihon_status", {});
      current.client.spirits().then(({ rooms }) => { knownRooms = rooms; }, () => {});
    }
  }

  pi.on("session_start", (_, ctx) => hook("SessionStart", ctx, () => {
    session?.close();
    session = undefined;
    detached = false;
    session = new Session();
    return select(session, ctx);
  }));

  pi.on("session_switch", ({ reason }, ctx) => {
    if (detached) return;
    return hook("SessionStart", ctx, () => select(active(), ctx, reason === "fork"));
  });
  pi.on("session_branch", (_, ctx) => {
    if (detached) return;
    return hook("SessionStart", ctx, () => select(active(), ctx, true));
  });

  pi.on("turn_end", (event, ctx) => {
    if (session) pi.appendEntry(session.clockKey(ctx), session.guard(ctx).endTurn());
    if (ctx.agent.kind === "sub") return session?.task?.turn(event);
  });

  pi.on("before_agent_start", (_, ctx) => {
    if (!session || ctx.agent.kind === "sub") return;
    return hook("PreInvocation", ctx, async () => {
      const current = active();
      // A failed refresh keeps the held fold: dropping it would change the start of the prompt.
      current.fold = await refreshFold(current, ctx, current.fold);
    }, "Orihon");
  });

  // OMP calls this for every provider request, even in runs that skip before_agent_start.
  // It never waits for the Host. Without a fold, OMP sends its whole history.
  pi.on("context", ({ messages }, ctx) => {
    if (!session) return;

    const fold = session.currentFold(ctx);
    const folded = fold ? foldContext(messages, ctx.sessionManager.getBranch(), session.config.room, fold) : messages;
    const visible = distinctPresence(folded);

    const missed = session.guards.get(execution(ctx))?.takeUndelivered();
    const prose = session.prose?.key === session.proseKey(ctx) ? session.prose : undefined;

    if (prose) {
      pi.appendEntry(prose.key, "");
      session.prose = undefined;
    }

    const text = [missed, prose?.text].filter(Boolean).join("\n\n");

    if (!text) return visible === messages ? undefined : { messages: visible };

    return { messages: [...visible, reminderMessage(text)] };
  });

  pi.on("before_agent_start", (event, ctx) => {
    if (detached) return;
    return hook("PreInvocation", ctx, () => active().beforeStart(event.prompt, ctx));
  });

  pi.on("tool_call", async (event, ctx) => {
    if (tools.some(tool => tool.name === event.toolName)) {
      await hook("ToolCall", ctx, () => { active().calls++; });
      if (!skills) return;
    }

    // OMP blocks a call whose hook times out, so the guard must not wait behind slow House requests.
    const current = session;

    const suggest = ctx.agent.kind === "main" && ["edit", "write", "ast_edit"].includes(event.toolName)
      ? projectReminder(ctx) : undefined;
    return current?.guard(ctx).tool(event, ctx, current.request.bind(current), current.config.token, skills, suggest);
  });

  function projectReminder(ctx: ExtensionContext) {
    const id = ctx.sessionManager.getSessionId();
    const key = "athanor.project-reminder";
    return (choices: string[]) => {
      if (id !== ctx.sessionManager.getSessionId()) return;
      if (ctx.sessionManager.getEntries().some(e => e.type === "custom" && e.customType === key && e.data === id)) return;

      pi.appendEntry(key, id);
      return `No active project set. Call set_active_project if this belongs to: ${choices.join(", ")}.`;
    };
  }

  pi.on("tool_result", (event, ctx) => session?.guards.get(execution(ctx))?.result(event));

  pi.on("agent_end", (event, ctx) => {
    if (event.willContinue || !session) return;

    const current = session;
    const key = current.proseKey(ctx);
    const prose = finalAnswer(event.messages);

    if (!prose) return;

    return hook("PostTurn", ctx, async () => {
      if (current !== session || key !== current.proseKey(ctx)) return;

      const text = await current.guard(ctx).prose(redact(prose, current.config.token), ctx, current.request.bind(current));

      if (!text || current !== session || key !== current.proseKey(ctx)) return;

      pi.appendEntry(key, text);
      current.prose = { key, text };
    }, "Lessons");
  });

  pi.on("agent_end", (event, ctx) => {
    if (event.willContinue || detached) return;
    if (ctx.agent.kind === "sub") return session?.task?.finish();

    // OMP can switch sessions while this run waits in the queue.
    const branch = ctx.sessionManager.getBranch();
    const id = ctx.sessionManager.getSessionId();

    return hook("PostTurn", ctx, async () => {
      const current = active();
      const marks = await archiveTurn(current, ctx, branch, id);
      if (ctx.sessionManager.getSessionId() !== id) return;
      for (const mark of marks) pi.appendEntry(turnEntry, {
        context: current.context.state,
        calls: current.calls,
        chat: current.chat.current,
        knock: current.knock.current,
        orihon: current.orihon.mode,
        ...mark,
      });
    });
  });

  pi.on("tool_result", (event, ctx) => session && structure.result(event, ctx, session));

  pi.on("session_shutdown", (_, ctx) => {
    // Interrupt a pending request before joining the queue: OMP bounds teardown.
    session?.close();

    return hook("Shutdown", ctx, () => {
      session?.client.close();
      session = undefined;
      showStatus(ctx, { state: "Idle" });
    });
  });

  pi.registerCommand("orihon", {
    description: "Show whether this room records conversations, or set it to off, log or fold",
    getArgumentCompletions: typed => orihonChoices
      .filter(choice => choice.startsWith(typed))
      .map(choice => ({ value: choice, label: choice })),
    handler: async (args, ctx) => {
      const choice = args.trim() || "status";

      if (!orihonChoices.includes(choice)) {
        ctx.ui.notify(`Usage: /orihon ${orihonChoices.join("|")}`, "warning");
        return;
      }

      try {
        const mode = await pipeline.run("Command", () => chooseMode(active(), choice));
        ctx.ui.notify(`Orihon: ${mode}`, "info");
      } catch (error) {
        ctx.ui.notify(`Athanor: ${error instanceof Error ? error.message : "Orihon unavailable"}`, "error");
      }
    },
  });

  // Last, so that a folded history already stands when the gate adds its warning.
  registerGate(pi);

  registerCommands(pi, {
    pipeline,
    current: () => session,
    active,
    rooms: () => knownRooms,
    attach,
    detach,
  });

  for (const { name, description, schema } of tools) {
    pi.registerTool({
      name,
      label: name,
      description,
      parameters: z.toJSONSchema(schema, { target: "draft-7", io: "input" }),
      execute: (callId, raw, signal, _update, ctx) => pipeline.run("ToolCall", async () => {
        signal?.throwIfAborted();
        const details = await active().tool(name, raw, ctx, callId);

        return { content: [{ type: "text" as const, text: JSON.stringify(details) }], details };
      }),
    });
  }
}
