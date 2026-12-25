import type { ExtensionAPI, ExtensionContext } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import { z } from "zod/v4";
import { catalog, parseTool } from "../core/src/catalog.ts";
import { HostClient } from "../core/src/client.ts";
import { resolveEnv } from "../core/src/env.ts";
import { ChatMirror, KnockMirror, OrihonMirror, type PanelState } from "../core/src/mirrors.ts";
import type { ServerResponse } from "../core/src/wire.ts";
import { Pipeline, type Stage } from "./pipeline.ts";
import { contextMessage, promptQuery, showStatus } from "./transcript.ts";

const tools = catalog.filter(tool => tool.surfaces.omp);

export default function athanor(pi: ExtensionAPI) {
  const pipeline = new Pipeline();
  let session: Session | undefined;

  function active() {
    if (!session) throw new Error("Athanor is not configured");

    return session;
  }

  // Ambient hooks must not block an ordinary OMP turn. Explicit tools below
  // reject instead: a missing Host receipt is never a successful write.
  async function hook<T>(stage: Stage, ctx: ExtensionContext, action: () => T | Promise<T>) {
    try {
      return await pipeline.run(stage, action);
    } catch {
      ctx.ui.notify(`Athanor: ${stage} unavailable`, "warning");
    }
  }

  pi.on("session_start", (_, ctx) => hook("SessionStart", ctx, () => {
    session?.client.close();
    session = undefined;
    session = new Session();
    showStatus(ctx, session.context);
  }));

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
      const reply = await current.request("prepare_context", { query, max_bytes: 8192 });

      if (reply.type !== "context_prepared") throw new Error("Unexpected context response");

      current.context = { state: "Live", value: current.config.room };

      return contextMessage(reply.text);
    } catch (error) {
      current.context = { state: "Failed", reason: "Context unavailable" };
      throw error;
    } finally {
      showStatus(ctx, current.context);
    }
  }));

  pi.on("tool_call", (event, ctx) => {
    if (!tools.some(tool => tool.name === event.toolName)) return;

    return hook("ToolCall", ctx, () => { active().calls++; });
  });

  pi.on("agent_end", (event, ctx) => {
    if (event.willContinue) return;

    return hook("PostTurn", ctx, () => {
      const current = active();
      pi.appendEntry("athanor.turn", {
        context: current.context.state,
        calls: current.calls,
        chat: current.chat.current,
        knock: current.knock.current,
        orihon: current.orihon.mode,
      });
    });
  });

  pi.on("session_shutdown", (_, ctx) => {
    // Interrupt a pending request before joining the queue: OMP bounds teardown.
    session?.client.close();

    return hook("Shutdown", ctx, () => {
      session?.client.close();
      session = undefined;
      showStatus(ctx, { state: "Idle" });
    });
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
  readonly config = resolveEnv();
  readonly client = new HostClient(this.config);
  readonly chat = new ChatMirror();
  readonly knock = new KnockMirror();
  readonly orihon = new OrihonMirror();
  context: PanelState<string> = { state: "Idle" };
  calls = 0;

  async request(name: string, raw: unknown): Promise<ServerResponse> {
    const command = parseTool(name, raw);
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
    }

    return reply;
  }
}
