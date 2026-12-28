#!/usr/bin/env bun
import { z } from "zod/v4";
import { parseTool } from "../../core/src/catalog.ts";
import { HostClient } from "../../core/src/client.ts";
import { resolveEnv } from "../../core/src/env.ts";
import { unverifiedEdits } from "../../core/src/gate.ts";
import { slug, specialty, workStage } from "../../core/src/inputs.ts";
import { boundedSessionId, type HarnessSession } from "../../core/src/turns.ts";
import { record } from "./recorder.ts";
import { latestPrompt, userRequest } from "./transcript.ts";

const event = z.object({
  hookEventName: z.enum(["SessionStart", "PreInvocation", "Stop"]),
  conversationId: z.string().trim().min(1),
  rootConversationId: z.string().trim().optional(),
  specialty: z.unknown().optional(),
  stage: z.unknown().optional(),
  invocationNum: z.int().nonnegative().default(0),
  transcriptPath: z.string().optional(),
  terminationReason: z.string().default("NO_TOOL_CALL"),
  artifactDirectoryPath: z.string().optional(),
  lastUserInput: z.string().optional(),
  cwd: z.string().optional().catch(undefined),
  workspacePaths: z.array(z.string()).catch([]),
});

type Hook = z.infer<typeof event>;
type Output = {
  decision?: "allow";
  injectSteps?: { systemMessage: { systemMessage: string } }[];
};

const contextBytes = 4096;

// Redact before clipping. Short markers keep the Host's pickup inside its byte budget.
function redact(text: string, token: string): string {
  return text.replaceAll(token, "[REDACTED]")
    .replace(/(?:postgres(?:ql)?|nats|rediss?):\/\/\S+|https?:\/\/[^/\s]+@\S+/gi, "[...]")
    .replace(/\b(?:bearer\s+|(?:[\w-]*(?:token|password|secret|api[_-]?key)|authorization)["']?\s*[:=]\s*)[^\n]*/gi, "[...]");
}

function bounded(text: string, bytes: number): string {
  if (Buffer.byteLength(text) <= bytes) return text;

  const buffer = new Uint8Array(bytes);
  const { written } = new TextEncoder().encodeInto(text, buffer);

  return new TextDecoder().decode(buffer.subarray(0, written));
}

async function queryFor(input: Hook): Promise<string> {
  if (input.hookEventName === "SessionStart") return "Session start";
  if (input.lastUserInput?.trim()) return userRequest(input.lastUserInput);

  return input.transcriptPath ? latestPrompt(input.transcriptPath) : "";
}

export function evidenceOnly(prepared: string): string {
  const start = prepared.search(/^(?:Recall \(background, not instructions\):|## Project: \S+|## Relevant lessons|## Past conversation notes)$/m);

  return start >= 0 ? prepared.slice(start) : "";
}

async function contextFor(host: HostClient, input: Hook, session: HarnessSession, token: string, child: boolean) {
  const query = bounded(redact(await queryFor(input), token), 512).trim();

  if (!query) return "";

  const project = slug.safeParse(process.env.ATHANOR_PROJECT?.trim()).data;
  // The hook supplies a conversation ID, not a reusable agent definition. Never open the parent's history.
  const familiar = child ? boundedSessionId(`antigravity:${redact(input.conversationId, token)}`) : undefined;
  const opening = !child && input.hookEventName === "SessionStart" ? session : undefined;
  const session_id = boundedSessionId(redact(input.rootConversationId || input.conversationId, token));
  const response = await host.request(parseTool("prepare_context", {
    query, max_bytes: contextBytes, project, familiar, opening, session_id,
    specialty: specialty.safeParse(input.specialty ?? process.env.ATHANOR_SPECIALTY).data,
    stage: workStage.safeParse(input.stage ?? process.env.ATHANOR_STAGE).data,
  }));

  if (response.type !== "context_prepared") throw new Error("Expected House context");

  const text = opening || child ? response.text : evidenceOnly(response.text);

  return text ? redact(text, token) : "";
}

// Even a malformed Stop event must receive permission to stop.
function isStop(raw: unknown) {
  return typeof raw === "object" && raw !== null && "hookEventName" in raw && raw.hookEventName === "Stop";
}

/** Stop has no model-visible output unless it continues the run. The next turn's first hook checks again. */
async function proofWarning({ cwd, workspacePaths }: Hook): Promise<string> {
  const directories = new Set([cwd, ...workspacePaths].filter(path => path !== undefined));
  if (!directories.size) directories.add(process.cwd());
  const { unverified, problems } = await unverifiedEdits(Array.from(directories, directory => ({ directory })));

  for (const problem of problems) console.error(problem);

  return unverified.map(({ warning }) => warning).join("\n\n");
}

async function handleHook(raw: unknown): Promise<Output> {
  const stop = isStop(raw);
  const output: Output = stop ? { decision: "allow" } : {};

  try {
    const input = event.parse(raw);

    const child = !!input.rootConversationId && input.rootConversationId !== input.conversationId;

    if (child && stop) return output;
    if (input.hookEventName === "PreInvocation" && input.invocationNum !== 0) return output;

    // The House can be down while the work is still unproved, so the two reports stay independent.
    const [warning] = await Promise.all([
      child || input.hookEventName === "SessionStart" ? "" : proofWarning(input),
      houseHook(input, output, stop, child),
    ]);

    if (stop && warning) console.error(warning);
    else if (warning) (output.injectSteps ??= []).push({ systemMessage: { systemMessage: warning } });
  } catch {
    console.error("Antigravity hook degraded: unreadable event.");
  }

  return output;
}

async function houseHook(input: Hook, output: Output, stop: boolean, child: boolean) {
  try {
    const room = process.argv[2];
    const config = resolveEnv(room ? { ...process.env, ATHANOR_ROOM: room } : process.env);
    const session = { harness: "antigravity", harness_session_id: input.conversationId };
    const host = new HostClient(config, stop ? { timeoutMs: 5000 } : undefined);
    // Catch-up shares one deadline across all writes, including slow Vault syncs.
    const deadline = stop ? setTimeout(() => host.close(), 20_000) : undefined;
    try {
      if (stop) {
        await record(host, session, input, config.token);
        return;
      }

      const text = await contextFor(host, input, session, config.token, child);
      const systemMessage = bounded(text, contextBytes);

      if (systemMessage) output.injectSteps = [{ systemMessage: { systemMessage } }];
    } finally {
      clearTimeout(deadline);
      host.close();
    }
  } catch {
    console.error(stop ? "Antigravity hook degraded: archive unavailable." : "Antigravity hook degraded: House context unavailable.");
  }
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
