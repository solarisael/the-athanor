import { lstatSync, realpathSync } from "node:fs";
import { homedir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { isMutateTool, mutateToolPaths } from "./recall-policy.ts";
import { roomBinding } from "./room.ts";
import { materializeStagePacket } from "./stage-packet.ts";
import { isWorkerSession } from "./worker-lifecycle.ts";
import { stagedWorkspace } from "./worker-scope.ts";

const stages = ["start", "plan", "build"];
const internal = /^[a-z][\w+.-]*:\/\//i;

function targetRoot(raw: string, cwd: string, required: Set<string>) {
  if (raw.startsWith("file://")) raw = fileURLToPath(raw);
  else if (internal.test(raw)) return;
  if (raw.startsWith("~/")) raw = path.join(homedir(), raw.slice(2));
  let target = path.resolve(cwd, raw);
  // A new file can also create its parents. Follow existing links before looking for policy.
  while (!lstatSync(target, { throwIfNoEntry: false })) target = path.dirname(target);
  const physical = realpathSync(target);
  const directory = lstatSync(physical).isDirectory() ? physical : path.dirname(physical);
  return stagedWorkspace(directory, required);
}

function destinations(name: string, input: any) {
  if (name === "write") return typeof input?.path === "string" ? [input.path] : [];
  if (typeof input?.input !== "string" && typeof input?.path === "string") return [input.path];
  const files = mutateToolPaths(name, input);
  for (const line of String(input?.input ?? "").split(/\r?\n/)) {
    if (line.startsWith("MV ")) files.push(line.slice(3).trim().replace(/^"(.*)"$/, "$1"));
  }
  return files;
}

function carries(payload: any, packet: string) {
  // Gemini parts carry no type; a call, response, or thought part is never prompt text.
  const prompt = (p: any) => typeof p?.text === "string" && p.text.includes(packet) &&
    (p.type === undefined ? !p.functionCall && !p.functionResponse && !p.thought : ["text", "input_text"].includes(p.type));
  const has = (content: any) => {
    if (typeof content === "string") return content.includes(packet);
    const parts = Array.isArray(content) ? content : content?.parts;
    return Array.isArray(parts) && parts.some(prompt);
  };

  const systems = [payload?.system, payload?.instructions, payload?.system_instruction, payload?.systemInstruction, payload?.config?.systemInstruction];
  const turns = [payload?.messages, payload?.input, payload?.contents].filter(Array.isArray).flat();
  return systems.some(has) || turns.some(m =>
    (m?.type === "user_input" || ["user", "developer", "system"].includes(m?.role)) && has(m.content ?? m.parts));
}

// Install once per adapter instance. A switch of home or conversation cannot inherit an earlier admission.
export function installParentLessons(pi: any, load = materializeStagePacket, resolve = roomBinding) {
  let owner = "";
  let generation = 0;
  const completed = new Set<string>();
  const required = new Set<string>();
  const pending = new Map<string, { loading: Promise<string>; text?: string; onWire: boolean }>();
  const responseCalls = new Set<string>();

  function binding(ctx: any) {
    if (isWorkerSession(ctx)) return;
    const b = resolve(ctx)?.binding;
    const key = b ? JSON.stringify([b.room, b.spirit, b.session]) : "";
    if (key !== owner) {
      owner = key;
      generation++;
      completed.clear();
      required.clear();
      pending.clear();
      responseCalls.clear();
    }
    return b;
  }

  pi.on("tool_call", async (e: any, ctx: any) => {
    if (!isMutateTool(e.toolName)) return;
    try {
      const b = binding(ctx);
      if (!b) return;
      const initialGeneration = generation;
      const files = destinations(e.toolName, e.input);
      if (!files.length) return { block: true, reason: "Could not determine the target file path for this edit; pass an explicit path." };
      const roots = new Set<string>();
      for (const file of files) {
        const root = targetRoot(file, ctx.cwd, required);
        if (root && !completed.has(root)) roots.add(root);
      }
      if (!roots.size) return;

      for (const root of roots) {
        required.add(root);
        let entry = pending.get(root);
        if (!entry) {
          entry = { loading: load(b, root, stages), onWire: false };
          pending.set(root, entry);
        }
        try {
          entry.text ??= await entry.loading;
        } catch (error) {
          if (pending.get(root) === entry) pending.delete(root);
          throw error;
        }
        if (generation !== initialGeneration || pending.get(root) !== entry) {
          return { block: true, reason: "Project lesson state refreshed; retry the edit." };
        }
      }

      if (!responseCalls.has(e.toolCallId) || [...roots].some(root => !pending.get(root)?.onWire)) {
        return { block: true, reason: "No files changed yet — this one-time pause lets the harness attach this project's stage lessons to the next turn. Read the attached project lessons, adjust if needed, and retry your edit." };
      }
      for (const root of roots) {
        completed.add(root);
        pending.delete(root);
      }
    } catch (error) {
      return { block: true, reason: `Parent project lesson check failed: ${error instanceof Error ? error.message : String(error)}` };
    }
  });

  pi.on("context", (e: any, ctx: any) => {
    if (!pending.size || !binding(ctx)) return;
    responseCalls.clear();
    const messages = [...e.messages];
    for (const entry of pending.values()) {
      entry.onWire = false;
      if (entry.text) messages.push({ role: "custom", customType: "athanor-parent-stage-lessons", content: entry.text, display: false, attribution: "agent", timestamp: Date.now() });
    }
    return { messages };
  });

  pi.on("before_provider_request", (e: any, ctx: any) => {
    if (!pending.size || !binding(ctx)) return;
    responseCalls.clear();
    for (const entry of pending.values()) entry.onWire = !!entry.text && carries(e.payload, entry.text);
  });

  // OMP can execute a streamed call before the assistant's message_end.
  pi.on("message_update", (e: any, ctx: any) => {
    const update = e.assistantMessageEvent;
    if (!pending.size || update?.type !== "toolcall_end" || !binding(ctx)) return;
    const call = update.toolCall ?? e.message?.content?.[update.contentIndex];
    if (call?.type === "toolCall" && isMutateTool(call.name)) responseCalls.add(call.id);
  });

  pi.on("message_end", (e: any, ctx: any) => {
    if (!pending.size || !binding(ctx) || e.message?.role !== "assistant") return;
    responseCalls.clear();
    if (e.message.stopReason !== "toolUse") return;
    for (const block of e.message.content) {
      if (block.type === "toolCall" && isMutateTool(block.name)) responseCalls.add(block.id);
    }
  });
  pi.on("agent_end", (_e: any, ctx: any) => {
    if (pending.size && binding(ctx)) pending.clear();
  });
}
