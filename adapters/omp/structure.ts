import { readFile, stat } from "node:fs/promises";
import { dirname } from "node:path";
import type { ExtensionContext, ToolResultEvent, ToolResultEventResult } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import { redact } from "../core/src/turns.ts";
import type { ServerResponse } from "../core/src/wire.ts";
import { editedFiles } from "./edited-files.ts";
import { absolutePath, ProjectFinder } from "./project.ts";

type Door = {
  config: { token: string };
  request(name: string, raw: unknown): Promise<ServerResponse>;
};

// Leave space for envelope metadata. Never send a partial file or split a syntax tree.
const frameBudget = 2 * 1024 * 1024 - 16_384;
const retryLimit = 2;
const maxBaselines = 16;
const sourceTools = new Set(["edit", "write", "ast_edit", "resolve", "bash"]);

async function readSource(path: string, signal: AbortSignal) {
  const file = await stat(path);

  if (!file.isFile() || file.size > frameBudget) throw new Error("Not a bounded source file");

  return readFile(path, { encoding: "utf8", signal });
}

/** A retry reports a failed quality check, not a failed write. The changes are already on disk. */
export class StructureGuard {
  readonly #attempts = new Map<string, number>();
  readonly #baselines = new Map<string, string>();
  readonly #projects = new ProjectFinder();

  async result(event: ToolResultEvent, ctx: ExtensionContext, door: Door): Promise<ToolResultEventResult | undefined> {
    if (!sourceTools.has(event.toolName)) return;

    const files = editedFiles(event, ctx.cwd);

    if (!files.size) return;

    const session = ctx.sessionManager.getSessionId();
    const signal = AbortSignal.timeout(5_000);
    const expired = new Promise<never>((_, reject) => {
      signal.addEventListener("abort", () => reject(signal.reason), { once: true });
    });
    const messages: string[] = [];
    let retry = false;
    let unavailable = false;

    for (const [path, snapshot] of files) {
      const key = JSON.stringify([session, ctx.agent.kind, ctx.agent.id, path]);
      // A retry's oldText is the broken edit, not the debt the agent inherited.
      const before = this.#attempts.has(key) ? this.#baselines.get(key) : snapshot.before;

      try {
        const check = this.#inspect(door, path, snapshot.source, before, signal);
        const { reply, baseline } = await Promise.race([check, expired]);

        if (session !== ctx.sessionManager.getSessionId()) return;

        const feedback = this.#feedback(key, reply, baseline, path, door.config.token);

        if (feedback.message) messages.push(feedback.message);
        retry ||= feedback.retry;
      } catch {
        unavailable = true;
        if (signal.aborted) break;
      }
    }

    if (unavailable) ctx.ui.notify("Athanor: a complete source check was unavailable. The edit is already applied.", "warning");
    if (!messages.length) return;

    const text = `Athanor: changes applied. ${retry ? "Structural check failed." : "Structural review."}\n\n${messages.join("\n\n")}`;

    return { content: [...event.content, { type: "text", text }], isError: event.isError || retry };
  }

  // Count consecutive failures, not identical prose: moving a line must not restart the loop.
  #feedback(key: string, reply: { message: string; retry: boolean }, baseline: string | undefined, path: string, token: string) {
    if (!reply.retry) {
      this.#attempts.delete(key);
      this.#baselines.delete(key);

      return reply;
    }

    const attempts = this.#attempts.get(key) ?? 0;

    if (attempts > retryLimit) return { retry: false, message: "" };

    // Retain only redacted snapshots that fit the wire. Eviction never resets a retry budget.
    if (attempts === 0 && baseline !== undefined) {
      if (this.#baselines.size >= maxBaselines) this.#baselines.delete(this.#baselines.keys().next().value!);
      this.#baselines.set(key, baseline);
    }

    this.#attempts.set(key, attempts + 1);

    if (attempts < retryLimit) return reply;

    return {
      retry: false,
      message: `${redact(path, token)}: structural retry limit reached. Review manually; no further forced retries until clean.`,
    };
  }

  async #inspect(door: Door, path: string, snapshot: string | undefined, before: string | undefined, signal: AbortSignal) {
    const local = absolutePath(path, ".");
    const source = snapshot ?? (local && await readSource(local, signal));

    if (source === undefined) throw new Error("No complete snapshot");

    const project = await this.#projects.find(local && dirname(local));
    signal.throwIfAborted();

    return inspect(door, path, project, source, before);
  }
}

async function inspect(
  door: Door, path: string, project: string | undefined, source: string, before: string | undefined,
) {
  const { token } = door.config;
  const request = {
    path: redact(path, token), project, source: redact(source, token), before: before && redact(before, token),
    function_lines: optionalLimit(process.env.ATHANOR_FUNCTION_LINES),
    file_lines: optionalLimit(process.env.ATHANOR_FILE_LINES),
  };

  // The baseline is optional. Drop it, never the resulting source, if both do not fit.
  if (request.source.length + (request.before?.length ?? 0) > frameBudget / 8 &&
      Buffer.byteLength(JSON.stringify(request)) > frameBudget) {
    request.before = undefined;
    if (Buffer.byteLength(JSON.stringify(request)) > frameBudget) throw new Error("Source exceeds Host frame");
  }

  const reply = await door.request("structural_check", request);

  if (reply.type !== "commons" || reply.action !== "structural_check") throw new Error("Unexpected structural response");

  return { reply, baseline: request.before };
}

function optionalLimit(value: string | undefined) {
  return value === undefined ? undefined : Number(value);
}
