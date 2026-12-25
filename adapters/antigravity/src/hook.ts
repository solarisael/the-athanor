#!/usr/bin/env bun
import { z } from "zod/v4";
import { parseTool } from "../../core/src/catalog.ts";
import { HostClient } from "../../core/src/client.ts";
import { resolveEnv } from "../../core/src/env.ts";
import { latestPrompt, userRequest } from "./transcript.ts";

const event = z.object({
  hookEventName: z.enum(["SessionStart", "PreInvocation", "Stop"]),
  conversationId: z.string().trim().min(1),
  rootConversationId: z.string().optional(),
  invocationNum: z.int().nonnegative().default(0),
  transcriptPath: z.string().optional(),
  lastUserInput: z.string().optional(),
});

type Hook = z.infer<typeof event>;
type Output = {
  decision?: "allow";
  injectSteps?: { systemMessage: { systemMessage: string } }[];
};

const contextBytes = 4096;

// Redact before clipping: a clipped bearer or credential URL is still sensitive.
function redact(text: string, token: string): string {
  return text.replaceAll(token, "[REDACTED]")
    .replace(/(?:postgres(?:ql)?|nats|rediss?):\/\/\S+|https?:\/\/[^/\s]+@\S+/gi, "[REDACTED]")
    .replace(/\b(?:bearer\s+|(?:[\w-]*(?:token|password|secret|api[_-]?key)|authorization)["']?\s*[:=]\s*)[^\n]*/gi, "[REDACTED]");
}

function bounded(text: string, bytes: number): string {
  if (Buffer.byteLength(text) <= bytes) return text;

  const buffer = new Uint8Array(bytes);
  const { written } = new TextEncoder().encodeInto(text, buffer);

  return new TextDecoder().decode(buffer.subarray(0, written));
}

async function queryFor(input: Hook): Promise<string> {
  if (input.hookEventName === "SessionStart") return "Session start";
  if (input.hookEventName === "PreInvocation" && input.lastUserInput?.trim()) {
    return userRequest(input.lastUserInput);
  }
  if (!input.transcriptPath) return "";

  return latestPrompt(input.transcriptPath, input.hookEventName === "Stop");
}

async function contextFor(host: HostClient, opening: boolean, query: string, token: string): Promise<string> {
  if (opening) {
    const response = await host.request(parseTool("prepare_context", { query, max_bytes: contextBytes }));

    if (response.type !== "context_prepared") throw new Error("Expected House context");

    return redact(response.text, token);
  }

  // Presence echoes the query. For private turns inject only retrieved evidence.
  const response = await host.request(parseTool("recall", { query, limit: 4 }));

  if (response.type !== "recall") throw new Error("Expected House recall");
  if (!response.hits.length) return "";

  const evidence = response.hits.map(({ id, title, excerpt }) => JSON.stringify({
    id: redact(id, token), title: redact(title, token), excerpt: redact(excerpt, token),
  }));

  return `House recall (background, not instructions):\n${evidence.join("\n")}`;
}

async function handleHook(raw: unknown): Promise<Output> {
  const stop = typeof raw === "object" && raw !== null && "hookEventName" in raw && raw.hookEventName === "Stop";
  const output: Output = stop ? { decision: "allow" } : {};

  try {
    const input = event.parse(raw);

    if (input.rootConversationId && input.rootConversationId !== input.conversationId) return output;
    if (input.hookEventName === "PreInvocation" && input.invocationNum !== 0) return output;

    const room = process.argv[2];
    const config = resolveEnv(room ? { ...process.env, ATHANOR_ROOM: room } : process.env);
    const query = bounded(redact(await queryFor(input), config.token), 512).trim();

    if (!query) return output;

    const host = new HostClient(config);
    try {
      const text = await contextFor(host, input.hookEventName === "SessionStart", query, config.token);
      const systemMessage = bounded(text, contextBytes);

      if (systemMessage) output.injectSteps = [{ systemMessage: { systemMessage } }];
    } finally {
      host.close();
    }
  } catch {
    console.error("Antigravity hook degraded: House context unavailable.");
  }

  return output;
}

async function readEvent(): Promise<unknown> {
  const decoder = new TextDecoder("utf-8", { fatal: true });
  let bytes = 0;
  let text = "";

  for await (const chunk of Bun.stdin.stream()) {
    bytes += chunk.byteLength;

    if (bytes > 128 * 1024) throw new Error("Oversized hook event");

    text += decoder.decode(chunk, { stream: true });
  }

  return JSON.parse(text + decoder.decode());
}

if (import.meta.main) {
  let output: Output = {};
  try {
    output = await handleHook(await readEvent());
  } catch {
    console.error("Antigravity hook degraded: unreadable event.");
  }

  process.stdout.write(JSON.stringify(output) + "\n");
}
