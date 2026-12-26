import type { ExtensionAPI, ExtensionContext } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import { z } from "zod/v4";
import { catalog, parseTool } from "../core/src/catalog.ts";
import { HostClient } from "../core/src/client.ts";
import { resolveEnv } from "../core/src/env.ts";
import { orihonMode } from "../core/src/inputs.ts";
import { ChatMirror, KnockMirror, OrihonMirror, type PanelState } from "../core/src/mirrors.ts";
import type { ServerResponse } from "../core/src/wire.ts";
import { archiveTurn, chooseMode, foldContext, refreshFold, turnEntry, type Fold } from "./orihon.ts";
import { TaskBook } from "./task-book.ts";
import { Pipeline, type Stage } from "./pipeline.ts";
import { ProjectFinder } from "./project.ts";
import { contextMessage, finalAnswer, promptQuery, redact, showStatus } from "./transcript.ts";
import { LessonGuard } from "./ttsr.ts";

const tools = catalog.filter(tool => tool.surfaces.omp);
const orihonChoices: readonly string[] = ["status", ...orihonMode.options];

export default function athanor(pi: ExtensionAPI) {
  const pipeline = new Pipeline();
  let session: Session | undefined;

  function active() {
    if (!session) throw new Error("Athanor is not configured");

    return session;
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

  pi.on("session_start", (_, ctx) => hook("SessionStart", ctx, async () => {
    session?.task?.close();
    session?.client.close();
    session = undefined;
    session = new Session();
    showStatus(ctx, session.context);
    if (ctx.agent.kind === "sub") {
      session.task = new TaskBook(session, ctx, mark => pi.appendEntry(turnEntry, mark));
      await session.task.start();
    } else {
      await session.request("orihon_status", {});
    }
  }));

  pi.on("turn_end", (event, ctx) => {
    if (ctx.agent.kind === "sub") return session?.task?.turn(event);
  });

  pi.on("before_agent_start", (_, ctx) => {
    if (!session || ctx.agent.kind === "sub") return;
    return hook("PreInvocation", ctx, async () => {
      const current = active();
      current.fold = await refreshFold(current, ctx, current.fold);
    }, "Orihon");
  });

  // OMP calls this for every provider request, even in runs that skip before_agent_start.
  // It never waits for the Host. Without a fold, OMP sends its whole history.
  pi.on("context", ({ messages }, ctx) => {
    if (!session) return;
    const fold = ctx.agent.kind === "sub" ? session.task?.fold
      : session.orihon.mode === "fold" ? session.fold : undefined;
    if (!fold) return;

    return { messages: foldContext(messages, ctx.sessionManager.getBranch(), session.config.room, fold) };
  });

  pi.on("before_agent_start", (event, ctx) => hook("PreInvocation", ctx, async () => {
    const current = active();
    const query = promptQuery(event.prompt, current.config.token);
    current.calls = 0;

    if (!query) {
      current.context = { state: "Idle" };
      showStatus(ctx, current.context);
      return;
    }

    current.context = { state: "Loading" };
    showStatus(ctx, current.context);
    try {
      const reply = await current.prepareContext(query, ctx);

      if (reply.type !== "context_prepared") throw new Error("Unexpected context response");

      current.context = { state: "Live", value: current.config.room };

      if (reply.text) return contextMessage(reply.text);
    } catch (error) {
      current.context = { state: "Failed", reason: "Context unavailable" };
      throw error;
    } finally {
      showStatus(ctx, current.context);
    }
  }));

  pi.on("tool_call", async (event, ctx) => {
    if (tools.some(tool => tool.name === event.toolName)) {
      await hook("ToolCall", ctx, () => { active().calls++; });
      return;
    }

    // OMP blocks a call whose hook times out, so the guard must not wait behind slow House requests.
    const current = session;

    return current?.guard.tool(event, ctx, current.request.bind(current), current.config.token);
  });

  pi.on("agent_end", (event, ctx) => {
    if (event.willContinue) return;
    if (ctx.agent.kind === "sub") return session?.task?.finish();

    // OMP can switch sessions while this run waits in the queue.
    const branch = ctx.sessionManager.getBranch();

    return hook("PostTurn", ctx, async () => {
      const current = active();
      const mark = await archiveTurn(current, ctx, branch);
      pi.appendEntry(turnEntry, {
        context: current.context.state,
        calls: current.calls,
        chat: current.chat.current,
        knock: current.knock.current,
        orihon: current.orihon.mode,
        ...mark,
      });

      const prose = finalAnswer(event.messages);

      if (prose) {
        await current.guard.prose(redact(prose, current.config.token), ctx, current.request.bind(current));
      }
    });
  });

  pi.on("session_shutdown", (_, ctx) => {
    // Interrupt a pending request before joining the queue: OMP bounds teardown.
    session?.task?.close();
    session?.client.close();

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

  for (const { name, description, schema } of tools) {
    pi.registerTool({
      name,
      label: name,
      description,
      parameters: z.toJSONSchema(schema, { target: "draft-7", io: "input" }),
      execute: (_id, raw, signal) => pipeline.run("ToolCall", async () => {
        signal?.throwIfAborted();
        const details = await active().request(name, raw);

        return { content: [{ type: "text" as const, text: JSON.stringify(details) }], details };
      }),
    });
  }
}

class Session {
  readonly startedAt = new Date().toISOString();
  readonly config = resolveEnv();
  readonly client = new HostClient(this.config);
  readonly guard = new LessonGuard();
  readonly chat = new ChatMirror();
  readonly knock = new KnockMirror();
  readonly orihon = new OrihonMirror();
  context: PanelState<string> = { state: "Idle" };
  fold?: Fold;
  task?: TaskBook;
  calls = 0;

  readonly #projects = new ProjectFinder();

  async prepareContext(query: string, ctx: ExtensionContext) {
    // Missing identity must never degrade into a request for the main agent's personal Recall.
    const familiar = ctx.agent.kind === "sub" ? ctx.agent.name : undefined;
    if (ctx.agent.kind === "sub" && !familiar) throw new Error("Missing subagent name");

    const project = await this.#projects.find(ctx.cwd);
    return this.request("prepare_context", { query, max_bytes: 8192, familiar, project });
  }

  async request(name: string, raw: unknown): Promise<ServerResponse> {
    let command = parseTool(name, raw);
    if (this.task && command.type === "research" &&
        (command.action === "orihon_record" || command.action === "orihon_read" || command.action === "orihon_fold_view")) {
      const book_id = command.action === "orihon_record" ? this.task.id : this.task.readDefault;
      if (book_id && !command.book_id) command = { ...command, book_id };
    }
    const reply = await this.client.request(command);

    switch (reply.type) {
      case "chat_say":
        this.chat.observe(reply);
        break;
      case "hallway_knock_create":
      case "hallway_knock_step":
        this.knock.observe(reply);
        break;
      case "orihon_mode_set":
        this.orihon.observe(reply);
        break;
      case "research":
        if (reply.action === "orihon_status") this.orihon.observe(reply);
        if (command.type === "research" && command.action === "orihon_record") this.task?.recorded(command.book_id);
        break;
    }

    return reply;
  }
}
