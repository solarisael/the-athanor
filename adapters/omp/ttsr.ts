import type { ExtensionContext, ToolCallEvent, ToolResultEvent } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import { HostFailure } from "../core/src/client.ts";
import { printable, redact } from "../core/src/turns.ts";
import type { ServerResponse } from "../core/src/wire.ts";
import { directoryPath, plannedActions, type Action } from "./actions.ts";
import { lessonSessionId, ProjectFinder, projectSessionId } from "./project.ts";
import type { Contacts, SkillHints } from "./skills.ts";

const maxTextLength = 65_536;
const maxPathLength = 512;
// The Host takes 16 surfaces, but 16 full ones can exceed its 2 MiB frame. The client then drops the connection.
const surfacesPerRequest = 8;

type Request = (name: string, raw: unknown) => Promise<ServerResponse>;
type Fire = Extract<ServerResponse, { action: "lessons_evaluate" }>["fired"][number];
type Surface =
  | { surface: "prose"; text: string }
  | { surface: "tool"; name: string; path: string | undefined; text?: string };
type ProjectSurfaces = [string | undefined, Surface[]][];

export function savedTurn(ctx: ExtensionContext, clock: string) {
  const entry = ctx.sessionManager.getBranch().findLast(item => item.type === "custom" && item.customType === clock);
  return entry?.type === "custom" && typeof entry.data === "number" ? entry.data : 1;
}

/** Checks agent output against the House lessons. Keep one guard per agent and session. */
export class LessonGuard {
  #session?: string;
  #projects = new ProjectFinder();
  #lastPath?: string;
  #first = true;
  #warned = false;
  readonly #pending = new Map<string, string>();

  constructor(private readonly timeoutMs = 5_000, private nextTurn = 1) {}

  get turn() {
    return this.nextTurn;
  }

  endTurn() {
    return ++this.nextTurn;
  }

  /** Blocks a call that breaks a `block` lesson. Shows `remind` lessons without blocking. */
  async tool(
    event: ToolCallEvent, ctx: ExtensionContext, request: Request, token: string, hints?: SkillHints,
    suggest?: (choices: string[]) => string | undefined,
  ): Promise<{ block: true; reason: string } | undefined> {
    const actions = plannedActions(event, ctx.cwd);

    if (!actions.length && !hints) return;

    const contacts: Contacts | undefined = hints || suggest ? { projects: new Set(), stages: new Set() } : undefined;
    const fired = actions.length
      ? await this.#check(ctx, request, () => this.#surfaces(actions, event.toolName, ctx.cwd, token), contacts)
      : [];
    const blocked = fired.some(({ urgency }) => urgency === "block");
    const notice = showLessons(ctx, fired.filter(({ urgency }) => urgency === "remind"), "info");
    const skills = contacts && await hints?.(ctx, event, actions, contacts);
    const nudge = contacts?.choices && !contacts.projects.size ? suggest?.(contacts.choices) : undefined;

    // Blocked calls never emit tool_result. Deliver the entire decision in the refusal.
    if (blocked) {
      const reason = [`Athanor blocked this call.`, describe(fired), skills, nudge].filter(Boolean).join("\n\n");
      return { block: true, reason };
    }

    const reminder = [notice, skills, nudge].filter(Boolean).join("\n\n");
    if (!reminder) return;

    // Nested calls return to their caller, not the model. Keep their reminders on the outer result.
    const id = event.parentToolCallId ?? event.toolCallId;
    const previous = this.#pending.get(id);
    this.#pending.set(id, previous ? `${previous}\n\n${reminder}` : reminder);
  }

  result(event: ToolResultEvent) {
    const text = this.#pending.get(event.toolCallId);

    if (!text) return;

    this.#pending.delete(event.toolCallId);

    return { content: [...event.content, { type: "text" as const, text }] };
  }

  /** A later gate can veto a call without emitting a result. The next provider request is the fallback. */
  takeUndelivered() {
    if (!this.#pending.size) return;

    const text = Array.from(this.#pending.values()).join("\n\n");
    this.#pending.clear();

    return text;
  }

  /** Final prose is already written. Return both severities for the next model request. */
  async prose(text: string, ctx: ExtensionContext, request: Request) {
    const fired = await this.#check(ctx, request, async () => {
      const project = this.#initialProject(ctx.cwd);
      const surfaces: Surface[] = Array.from(pieces(text), text => ({ surface: "prose", text }));

      return [[await project, surfaces]];
    }, undefined, Math.max(1, this.nextTurn - 1));

    return showLessons(ctx, fired, fired.some(({ urgency }) => urgency === "block") ? "warning" : "info");
  }

  /** OMP blocks the call when a hook throws or hangs. A failure here must never do that, so it becomes a notice. */
  async #check(
    ctx: ExtensionContext, request: Request, collect: () => Promise<ProjectSurfaces>, contacts?: Contacts,
    completedTurn?: number,
  ): Promise<Fire[]> {
    // A universal lesson can fire once for each project in a single edit.
    const fired = new Map<number, Fire>();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const expired = new Promise<never>((_, reject) => {
      timer = setTimeout(() => reject(new Error("Lesson check timed out")), this.timeoutMs);
    });

    try {
      const session_id = lessonSessionId(ctx);
      const project_session_id = ctx.agent.kind === "sub" ? projectSessionId(ctx) : undefined;
      this.#enter(session_id);
      // agent_end supplies final prose after turn_end advanced the counter.
      const turn = completedTurn ?? this.nextTurn;

      for (const [project, surfaces] of await Promise.race([collect(), expired])) {
        for (let at = 0; at < surfaces.length; at += surfacesPerRequest) {
          const reply = await Promise.race([
            request("lessons_evaluate", {
              session_id, project_session_id, project, turn, surfaces: surfaces.slice(at, at + surfacesPerRequest),
            }),
            expired,
          ]);

          if (reply.type !== "commons" || reply.action !== "lessons_evaluate") {
            throw new Error("Unexpected lessons response");
          }

          for (const fire of reply.fired) fired.set(fire.lesson_id, fire);
          if (reply.active_project) contacts?.projects.add(reply.active_project);
          if (contacts) contacts.choices = reply.project_choices;
          for (const stage of reply.stages) contacts?.stages.add(stage);

          this.#warned = false;
        }
      }
    } catch (error) {
      // A Vault House has no lessons, so there is nothing to report.
      const vault = error instanceof HostFailure && error.failure.code === "postgres_required";

      if (!vault && !this.#warned) {
        this.#warned = true;
        ctx.ui.notify("Athanor: lessons unavailable, so nothing is checked against them", "warning");
      }
    } finally {
      clearTimeout(timer);
    }

    return [...fired.values()];
  }

  /** OMP can switch sessions without a new session_start. The next session starts with no known project. */
  #enter(session: string) {
    if (session === this.#session) return;

    if (this.#session !== undefined) this.nextTurn = 1;
    this.#session = session;
    this.#pending.clear();

    this.#projects = new ProjectFinder();
    this.#lastPath = undefined;
    this.#first = true;
  }

  /** The Host owns the latch. Never submit a stale local project after a remote contact or /magus. */
  #initialProject(cwd: string) {
    if (!this.#first) return;
    this.#first = false;
    return this.#projects.find(cwd);
  }

  async #surfaces(actions: Action[], name: string, cwd: string, token: string) {
    const groups: ProjectSurfaces = [];
    for (const action of actions) {
      const project = action.project ?? (action.named ? await this.#projects.find(action.directory) : await this.#initialProject(cwd));
      this.#first = false;
      if (action.named) this.#lastPath = action.path;

      const previous = groups.at(-1);
      if (!previous || previous[0] !== project) groups.push([project, []]);
      const group = groups[groups.length - 1][1];

      // Redact before any cut, because a cut token no longer matches.
      const path = wirePath(redact(action.path ?? this.#lastPath ?? directoryPath(cwd), token));
      const before = group.length;
      for (const text of pieces(redact(action.text, token))) {
        group.push({ surface: "tool", name, path, text });
      }
      if (path && group.length === before) group.push({ surface: "tool", name, path });
    }
    return groups;
  }
}

/** Splits text at line ends to fit the wire, which also refuses blank text, control characters and lone surrogates. */
function* pieces(text: string): Generator<string> {
  const clean = printable(text);

  for (let start = 0; start < clean.length;) {
    let piece = clean.slice(start, start + maxTextLength);

    if (start + piece.length < clean.length) {
      const lineEnd = piece.lastIndexOf("\n") + 1;
      // A cut inside one long line must not split a surrogate pair.
      piece = lineEnd ? piece.slice(0, lineEnd) : piece.replace(/[\uD800-\uDBFF]$/, "");
    }

    start += piece.length;

    if (hasText(piece)) yield piece;
  }
}

/**
 * Keeps the end of a long path, because globs start with `**` and the extension names the language.
 * The wire refuses a blank path, and a refused request checks nothing, so a blank path is left out.
 */
function wirePath(path: string): string | undefined {
  const clean = printable(path.replaceAll("\\", "/"));

  if (clean.length <= maxPathLength) return hasText(clean) ? clean : undefined;

  // The cut must not split a surrogate pair.
  const end = clean.slice(-maxPathLength).replace(/^[\uDC00-\uDFFF]/, "");

  return [end.slice(end.indexOf("/") + 1), end].find(hasText);
}

/** Matches the wire's own test for blank text. */
function hasText(text: string): boolean {
  return /[^\p{White_Space}\u200b-\u200d\ufeff]/u.test(text);
}

function describe(fires: Fire[]): string {
  return fires.map(({ lesson_id, title, urgency, matched_pattern, body }) => {
    if (urgency === "block") return `Lesson ${lesson_id}: ${title}\nMatched: ${matched_pattern}\n\n${body}`;

    const card = body === title ? title : `${title} — ${body}`;
    return `Lesson ${lesson_id}: ${card.replace(/[\r\n\u2028\u2029]+/g, " ")}`;
  }).join("\n\n");
}

function showLessons(ctx: ExtensionContext, fires: Fire[], type: "info" | "warning") {
  if (!fires.length) return;

  const text = `Athanor reminder\n\n${describe(fires)}`;
  ctx.ui.notify(text, type);

  return text;
}
