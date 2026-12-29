import type { ExtensionContext } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import { parseTool } from "../core/src/catalog.ts";
import { HostClient } from "../core/src/client.ts";
import { resolveEnv } from "../core/src/env.ts";
import { ChatMirror, KnockMirror, OrihonMirror, type PanelState } from "../core/src/mirrors.ts";
import { printable, redact } from "../core/src/turns.ts";
import type { ServerResponse } from "../core/src/wire.ts";
import { AgentHints } from "./frontmatter.ts";
import { chooseMode, ompSession, type Fold } from "./orihon.ts";
import { familiarFor, lessonSessionId, ProjectFinder, projectSessionId } from "./project.ts";
import type { TaskBook } from "./task-book.ts";
import { contextMessage, promptQuery, showStatus } from "./transcript.ts";
import { LessonGuard, savedTurn } from "./ttsr.ts";

export function execution(ctx: ExtensionContext) {
  return JSON.stringify([ctx.sessionManager.getSessionId(), ctx.agent.kind, ctx.agent.id]);
}

const lessonTools = new Set(["active_project", "set_active_project", "prepare_context", "lessons_evaluate"]);

export class Session {
  startedAt = new Date().toISOString();
  readonly config: ReturnType<typeof resolveEnv>;
  readonly client: HostClient;

  constructor(roomOverride?: string) {
    this.config = resolveEnv(roomOverride ? { ...process.env, ATHANOR_ROOM: roomOverride } : process.env);
    this.client = new HostClient(this.config);
  }

  close() {
    this.task?.close();
    this.client.close();
  }

  currentFold(ctx: ExtensionContext) {
    if (ctx.agent.kind === "sub") return this.task?.fold;

    return this.orihon.mode === "fold" ? this.fold : undefined;
  }

  readonly guards = new Map<string, LessonGuard>();
  readonly hints = new AgentHints();
  prose?: { key: string; text: string };

  proseKey(ctx: ExtensionContext) {
    return `athanor.lessons:${this.config.room}:${execution(ctx)}`;
  }

  // Parked subagents reopen the same branch but get a fresh extension instance.
  restoreLessons(ctx: ExtensionContext) {
    this.guards.clear();
    this.hints.clear();
    const key = this.proseKey(ctx);
    const last = ctx.sessionManager.getBranch().findLast(entry => entry.type === "custom" && entry.customType === key);

    this.prose = last?.type === "custom" && typeof last.data === "string" && last.data ? { key, text: last.data } : undefined;
  }

  guard(ctx: ExtensionContext) {
    const key = execution(ctx);
    const existing = this.guards.get(key);

    if (existing) return existing;

    const guard = new LessonGuard(undefined, savedTurn(ctx, this.clockKey(ctx)));
    this.guards.set(key, guard);

    return guard;
  }

  clockKey(ctx: ExtensionContext) {
    return `athanor.lesson-turn:${this.config.room}:${execution(ctx)}`;
  }

  readonly chat = new ChatMirror();
  readonly knock = new KnockMirror();
  readonly orihon = new OrihonMirror();
  context: PanelState<string> = { state: "Idle" };
  fold?: Fold;
  opened?: string;
  task?: TaskBook;
  calls = 0;

  readonly #projects = new ProjectFinder();

  async beforeStart(prompt: string, ctx: ExtensionContext) {
    const query = promptQuery(prompt, this.config.token);
    this.calls = 0;

    if (!query) {
      this.context = { state: "Idle" };
      showStatus(ctx, this.context);
      return;
    }

    this.context = { state: "Loading" };
    showStatus(ctx, this.context);
    try {
      const id = ctx.sessionManager.getSessionId();
      const first = ctx.agent.kind !== "sub" && this.opened !== id;
      const folded = this.orihon.mode === "fold" && this.fold?.view.end;
      const reply = await this.prepareContext(query, ctx, first && !folded ? id : undefined);

      if (reply.type !== "context_prepared") throw new Error("Unexpected context response");
      if (id !== ctx.sessionManager.getSessionId()) return;
      if (first) this.opened = id;
      this.context = { state: "Live", value: this.config.room };

      if (reply.text) {
        const reset = ctx.sessionManager.getBranch().findLast(entry => entry.type === "compaction" || entry.type === "reset_boundary");
        return contextMessage(reply.text, JSON.stringify([this.config.room, execution(ctx), reset?.id]));
      }
    } catch (error) {
      this.context = { state: "Failed", reason: "Context unavailable" };
      throw error;
    } finally {
      showStatus(ctx, this.context);
    }
  }

  private async prepareContext(query: string, ctx: ExtensionContext, openingId?: string) {
    const familiar = familiarFor(ctx);
    const session_id = projectSessionId(ctx);
    const [project, hints] = await Promise.all([this.#projects.find(ctx.cwd), this.hints.get(ctx)]);
    const opening = openingId ? ompSession(openingId) : undefined;
    return this.request("prepare_context", { query, max_bytes: 8192, familiar, project, opening, session_id, ...hints });
  }

  async tool(name: string, raw: unknown, ctx: ExtensionContext, callId: string) {
    const id = ctx.sessionManager.getSessionId();

    if (raw && typeof raw === "object") {
      if (name === "wake") return this.request(name, { session: ompSession(id), ...raw });
      if (lessonTools.has(name)) return this.lessonTool(name, raw, ctx);
      if (name === "orihon_record" && "text" in raw && typeof raw.text === "string") {
        if (!this.task && !("book_id" in raw && raw.book_id) && await chooseMode(this, "status") === "off") {
          throw new Error("orihon_off: orihon recording is off");
        }
        const text = printable(redact(raw.text, this.config.token));
        const origin = { ...ompSession(id), source_turn_id: `${id}:call:${callId}` };
        return this.request(name, { ...raw, text, origin });
      }
    }
    return this.request(name, raw);
  }

  private async lessonTool(name: string, raw: object, ctx: ExtensionContext) {
    const session_id = projectSessionId(ctx);
    const child = ctx.agent.kind === "sub";

    if (name === "set_active_project" && child) throw new Error("Only the primary agent can pin a project");
    if (name === "active_project" || name === "set_active_project") return this.request(name, { ...raw, session_id });

    const project = "project" in raw ? raw.project : await this.#projects.find(ctx.cwd);

    if (name === "lessons_evaluate") {
      const turn = this.guard(ctx).turn;

      return this.request(name, {
        ...raw, project, turn, session_id: lessonSessionId(ctx), project_session_id: child ? session_id : undefined,
      });
    }

    // Explicit calls cannot opt a child into room Recall or another familiar's continuity.
    const familiar = familiarFor(ctx);
    const hints = await this.hints.get(ctx);
    return this.request(name, { ...hints, ...raw, project, session_id, opening: undefined, ...(familiar && { familiar }) });
  }

  #scopedCommand(name: string, raw: unknown) {
    let command = parseTool(name, raw);
    if (this.task && command.type === "research" &&
        (command.action === "orihon_record" || command.action === "orihon_read" || command.action === "orihon_fold_view")) {
      const book_id = command.action === "orihon_record" ? this.task.id : this.task.readDefault;
      if (book_id && !command.book_id) command = { ...command, book_id };
    }

    return command;
  }

  async request(name: string, raw: unknown): Promise<ServerResponse> {
    const command = this.#scopedCommand(name, raw);
    const reply = await this.client.request(command);

    switch (reply.type) {
      case "chat_say":
        this.chat.observe(reply);
        break;
      case "hallway_knock_create":
      case "hallway_knock_step":
        this.knock.observe(reply);
        break;
      case "library":
        if ((reply.action === "recall_policy_read" || reply.action === "recall_policy_set") &&
            reply.policy.requested_mode === "quiet") this.fold = undefined;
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
