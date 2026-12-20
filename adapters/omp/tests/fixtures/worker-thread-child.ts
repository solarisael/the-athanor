// Real Bun Worker thread entry used by worker-lifecycle.test.ts to exercise
// the genuine cross-isolate (`w1`) boundary: every module-level registry in
// worker-lifecycle.ts and session.ts starts completely empty in this thread.

import { z } from "zod";
import { installWorkerLifecycle } from "../../house-proof/worker-lifecycle.ts";

declare const self: Worker;

type RunMessage = {
  sessionId: string;
  agentId: string;
  agentName: string;
  task: string;
  cwd: string;
  sessionFile: string;
  artifactsDir: string;
  env: Record<string, string | undefined>;
  outgoingTokens?: number;
  skipOutgoing?: boolean;
};

self.onmessage = async (event: MessageEvent<RunMessage>) => {
  const msg = event.data;
  try {
    for (const [key, value] of Object.entries(msg.env)) {
      if (value === undefined) delete process.env[key];
      else process.env[key] = value;
    }

    const handlers = new Map<string, Array<(ev: any, ctx: any) => unknown>>();
    const entries: any[] = [];
    const emittedEvents: Array<{ name: string; payload: unknown }> = [];
    const state = {
      usage: { tokens: msg.outgoingTokens ?? 9_000, contextWindow: 128_000 },
      aborted: 0,
    };

    const pi = {
      zod: z,
      events: {
        on() { return () => {}; },
        emit(name: string, payload: unknown) {
          emittedEvents.push({ name, payload });
        },
      },
      on(name: string, handler: (ev: any, ctx: any) => unknown) {
        handlers.set(name, [...(handlers.get(name) ?? []), handler]);
      },
      appendEntry(customType: string, data: unknown) {
        entries.push({ type: "custom", customType, data: structuredClone(data) });
      },
      sendMessage() {},
      registerTool() {},
    };

    installWorkerLifecycle(pi);

    const ctx = {
      cwd: msg.cwd,
      agent: { kind: "sub", id: msg.agentId, name: msg.agentName, depth: 1, parentId: "Main" },
      sessionManager: {
        getSessionId: () => msg.sessionId,
        getEntries: () => entries,
        getSessionFile: () => msg.sessionFile,
        getArtifactsDir: () => msg.artifactsDir,
      },
      model: { api: "openai-responses", contextWindow: 128_000, maxTokens: 1_024 },
      getContextUsage: () => state.usage,
      abort: () => { state.aborted += 1; },
    };

    const emit = async (name: string, ev: any): Promise<any> => {
      let result: unknown;
      for (const handler of handlers.get(name) ?? []) {
        const value = await handler({ type: name, ...ev }, ctx);
        if (value !== undefined) result = value;
      }
      return result;
    };

    const prompt = `Complete assignment thoroughly:\n\n${msg.task}`;
    const started = await emit("before_agent_start", {
      prompt,
      systemPrompt: ["Native worker instructions."],
    });

    const instructions = Array.isArray(started?.systemPrompt) ? started.systemPrompt.join("\n\n") : "";
    if (!msg.skipOutgoing) {
      await emit("context", { messages: [{ role: "user", content: prompt }] });
      await emit("before_provider_request", { payload: { instructions, max_output_tokens: 512 } });
    }
    const editResult = await emit("tool_call", {
      toolName: "edit",
      toolCallId: `edit-${msg.sessionId}`,
      input: { path: "hinge.ts" },
    });

    self.postMessage({
      ok: true,
      started,
      instructions,
      aborted: state.aborted,
      editResult,
      entries,
      emittedEvents,
    });
  } catch (error) {
    self.postMessage({
      ok: false,
      error: error instanceof Error ? `${error.name}: ${error.message}` : String(error),
    });
  }
};
