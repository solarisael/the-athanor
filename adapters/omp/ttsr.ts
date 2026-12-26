import { dirname } from "node:path";
import type { ExtensionContext, ToolCallEvent } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import { HostFailure } from "../core/src/client.ts";
import { printable, redact } from "../core/src/turns.ts";
import type { ServerResponse } from "../core/src/wire.ts";
import { absolutePath, commandDirectory, namedPath, ProjectFinder } from "./project.ts";

const maxTextLength = 65_536;
const maxPathLength = 512;
// The Host takes 16 surfaces, but 16 full ones can exceed its 2 MiB frame. The client then drops the connection.
const surfacesPerRequest = 8;

type Request = (name: string, raw: unknown) => Promise<ServerResponse>;
type Fire = Extract<ServerResponse, { action: "lessons_evaluate" }>["fired"][number];
type Surface =
  | { surface: "prose"; text: string }
  | { surface: "tool"; name: string; path: string | undefined; text: string };
type ProjectSurfaces = Map<string | undefined, Surface[]>;

/** Checks agent output against the House lessons. Keep one guard for each OMP extension instance. */
export class LessonGuard {
  #session?: string;
  #projects = new ProjectFinder();
  #lastTouched?: Place;
  #warned = false;

  constructor(private readonly timeoutMs = 5_000) {}

  /** Blocks a call that breaks a `block` lesson. Shows `remind` lessons without blocking. */
  async tool(
    event: ToolCallEvent, ctx: ExtensionContext, request: Request, token: string,
  ): Promise<{ block: true; reason: string } | undefined> {
    const actions = plannedActions(event, ctx.cwd);

    if (!actions.length) return undefined;

    const fired = await this.#check(ctx, request, async () => {
      const surfaces: ProjectSurfaces = new Map();

      for (const action of actions) {
        const { path, project } = await this.#locate(action, ctx.cwd);
        const group = surfaces.get(project) ?? [];
        surfaces.set(project, group);

        // Redact before any cut, because a cut token no longer matches.
        const sentPath = wirePath(redact(path, token));

        for (const text of pieces(redact(action.text, token))) {
          group.push({ surface: "tool", name: event.toolName, path: sentPath, text });
        }
      }

      return surfaces;
    });
    const blocks = fired.filter(({ urgency }) => urgency === "block");
    showLessons(ctx, fired.filter(({ urgency }) => urgency === "remind"), "info");

    return blocks.length ? { block: true, reason: `Athanor blocked this call.\n\n${describe(blocks)}` } : undefined;
  }

  /** Final prose is already written, so even a `block` lesson can only be shown. */
  async prose(text: string, ctx: ExtensionContext, request: Request): Promise<void> {
    const fired = await this.#check(ctx, request, async () => {
      const project = await this.#recentProject(ctx.cwd);
      const surfaces: Surface[] = Array.from(pieces(text), text => ({ surface: "prose", text }));

      return new Map([[project, surfaces]]);
    });

    showLessons(ctx, fired, fired.some(({ urgency }) => urgency === "block") ? "warning" : "info");
  }

  /** OMP blocks the call when a hook throws or hangs. A failure here must never do that, so it becomes a notice. */
  async #check(
    ctx: ExtensionContext, request: Request, collect: () => Promise<ProjectSurfaces>,
  ): Promise<Fire[]> {
    // A universal lesson can fire once for each project in a single edit.
    const fired = new Map<number, Fire>();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const expired = new Promise<never>((_, reject) => {
      timer = setTimeout(() => reject(new Error("Lesson check timed out")), this.timeoutMs);
    });

    try {
      const session_id = this.#enter(ctx.sessionManager.getSessionId());

      for (const [project, surfaces] of await Promise.race([collect(), expired])) {
        for (let at = 0; at < surfaces.length; at += surfacesPerRequest) {
          const reply = await Promise.race([
            request("lessons_evaluate", { session_id, project, surfaces: surfaces.slice(at, at + surfacesPerRequest) }),
            expired,
          ]);

          if (reply.type !== "commons" || reply.action !== "lessons_evaluate") {
            throw new Error("Unexpected lessons response");
          }

          for (const fire of reply.fired) fired.set(fire.lesson_id, fire);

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
  #enter(session: string): string {
    if (session !== this.#session) {
      this.#session = session;
      this.#projects = new ProjectFinder();
      this.#lastTouched = undefined;
    }

    return session.slice(0, 128);
  }

  /** Remembers each local place that a call names. A call that names none continues at the last one. */
  async #locate(action: Action, cwd: string): Promise<Place> {
    if (!action.named) {
      const path = action.path ?? this.#lastTouched?.path ?? directoryPath(cwd);

      return { path, project: await this.#recentProject(cwd) };
    }

    const place = { path: action.path, project: await this.#projects.find(action.directory) };

    if (action.directory) this.#lastTouched = place;

    return place;
  }

  /** The session directory is often a room, so it only counts before anything is touched. */
  async #recentProject(cwd: string): Promise<string | undefined> {
    return this.#lastTouched ? this.#lastTouched.project : this.#projects.find(cwd);
  }
}

type Place = { path: string; project: string | undefined };

/** New text that a tool call is about to write or run. */
type Action = { text: string } & (
  /** The project search starts at the directory. A URL has none. */
  | { named: true; path: string; directory?: string }
  /** A command still runs in the session directory. An edit without a path has nothing to give. */
  | { named: false; path?: string }
);

function plannedActions(event: ToolCallEvent, cwd: string): Action[] {
  const input = event.input as Record<string, unknown>;

  switch (event.toolName) {
    case "write": return [fileAction(namedPath(input), textOf(input.content), cwd)];
    case "edit": return editActions(input, cwd);
    case "ast_edit": {
      const ops = Array.isArray(input.ops) ? input.ops : [];
      const text = ops.map(op => textOf(fieldsOf(op).out)).filter(Boolean).join("\n");
      const paths = Array.isArray(input.paths) ? input.paths : [namedPath(input)];

      return paths.map(path => fileAction(textOf(path), text, cwd));
    }
    case "bash": {
      const command = textOf(input.command);
      const target = commandDirectory(command);
      const directory = target && absolutePath(target, cwd);

      return [directory
        ? { text: command, named: true, path: directoryPath(directory), directory }
        : { text: command, named: false, path: directoryPath(cwd) }];
    }
    case "eval": return [{ text: textOf(input.code), named: false, path: directoryPath(cwd) }];
    default: return [];
  }
}

/** Only new text counts. An edit that removes a violation still quotes it as old text. */
function editActions(input: Record<string, unknown>, cwd: string): Action[] {
  const sharedPath = namedPath(input);
  const patch = input.input ?? input._input;

  if (typeof patch === "string") {
    return patchSections(patch).map(({ path, added }) => fileAction(path ?? sharedPath, added.join("\n"), cwd));
  }

  const edits = Array.isArray(input.edits) ? input.edits.map(fieldsOf) : [];
  const files = new Map<string | undefined, string[]>();

  for (const edit of [input, ...edits]) {
    const path = namedPath(edit) ?? sharedPath;
    const added = writtenText(edit);

    if (path || added.length) files.set(path, [...files.get(path) ?? [], ...added]);
  }

  return Array.from(files, ([path, added]) => fileAction(path, added.join("\n"), cwd));
}

function writtenText({ new_string, newText, diff, op }: Record<string, unknown>): string[] {
  const added = op === "create" ? textOf(diff) : diffText(textOf(diff));

  return [textOf(new_string), textOf(newText), added].filter(Boolean);
}

/** Keeps the added lines of a diff. Text without any diff marks is all new. */
function diffText(diff: string): string {
  if (!/^(?:@@|[+-])/m.test(diff)) return diff;

  return diff.split(/\r?\n/)
    // `+++ ` names the new file in a unified diff.
    .filter(line => line.startsWith("+") && !line.startsWith("+++ "))
    .map(line => line.slice(1))
    .join("\n");
}

function fileAction(path: string | undefined, text: string, cwd: string): Action {
  if (!path) return { text, named: false };

  const file = absolutePath(path, cwd);

  return file ? { text, named: true, path: file, directory: dirname(file) } : { text, named: true, path };
}

// Without the final slash, a directory such as three.js reads as a script and `**/three.js/**` does not match it.
function directoryPath(directory: string): string {
  return directory.endsWith("/") ? directory : `${directory}/`;
}

type PatchFormat = {
  /** Names the file that the next lines change. Until another marker, `+` starts each new line. */
  file: RegExp;
  /** Every line after this is new text. */
  text?: RegExp;
  /** Lines after this are old text, or the action has none. */
  skip?: RegExp;
};

const patchFormats: PatchFormat[] = [
  // @@:open, @@:find, @@:rep
  { file: /^@@:open[ \t]+(.+)$/, text: /^@@:(?:repn?|before|after)\b/, skip: /^@@:[a-z]/ },
  // *** Edit File:, *** Find, *** Replace
  {
    file: /^[ \t]*\*{3}[ \t]+Edit[ \t]+File:(.+)$/i,
    text: /^[ \t]*\*{3}[ \t]+(?:Replace|Insert[ \t]+(?:Before|After))(?:[ \t]+Block:.*|[ \t]*)$/i,
    skip: /^[ \t]*\*{3}[ \t]+(?:Find(?:[ \t]+all)?[ \t]*$|(?:Cut|Paste|Delete[ \t]+Block|End[ \t]+Patch)\b)/i,
  },
  // *** Add File:, *** Update File:
  { file: /^\*{3} (?:Add|Update) File:(.+)$/, skip: /^\*{3} Delete File:/ },
  // [path#TAG] or the legacy ¶path#TAG, PUT 1.=2:
  { file: /^(?:\[(.+?)(?:#[0-9A-F]{4})?\]|\s*¶+(?!¶)(.+?)(?:#[0-9A-F]{4})?)\s*$/i },
];

/**
 * Splits a raw patch into the new text for each file. The first marker decides the format.
 * enough: a magic-mode edit describes its change in words, and a second model writes the code after
 * this hook. Only that description is checked until OMP exposes the final patch.
 */
function patchSections(input: string): { path?: string; added: string[] }[] {
  // OMP ignores a leading byte order mark, which would hide the first header here.
  const patch = input.replace(/^\uFEFF/, "");
  // Text before the first file header has no path of its own.
  const sections: { path?: string; added: string[] }[] = [{ added: [] }];
  let format: PatchFormat | undefined;
  let lines: "marked" | "new" | "old" = "marked";

  for (const line of patch.split(/\r?\n/)) {
    format ??= patchFormats.find(({ file, text, skip }) => file.test(line) || text?.test(line) || skip?.test(line));

    if (!format) continue;

    const header = format.file.exec(line);
    const path = header?.[1] ?? header?.[2];

    if (path) {
      sections.push({ path: path.trim().replace(/^(["'])(.+)\1$/, "$2"), added: [] });
      lines = "marked";
    } else if (format.text?.test(line)) {
      lines = "new";
    } else if (format.skip?.test(line)) {
      lines = "old";
    } else if (lines === "new") {
      // A literal row that looks like an @@: marker carries one more backslash.
      sections.at(-1)?.added.push(line.replace(/^\\(?=\\*@@:)/, ""));
    } else if (lines === "marked" && line.startsWith("+")) {
      sections.at(-1)?.added.push(line.slice(1));
    }
  }

  if (!format) return [{ added: [diffText(patch)] }];

  return sections.filter(({ path, added }) => path || added.length);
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

function fieldsOf(value: unknown): Record<string, unknown> {
  return typeof value === "object" && value !== null ? { ...value } : {};
}

function textOf(value: unknown): string {
  return typeof value === "string" ? value : "";
}

function describe(fires: Fire[]): string {
  return fires.map(({ lesson_id, title, urgency, matched_pattern, body }) => {
    if (urgency === "block") return `Lesson ${lesson_id}: ${title}\nMatched: ${matched_pattern}\n\n${body}`;

    const card = body === title ? title : `${title} — ${body}`;
    return `Lesson ${lesson_id}: ${card.replace(/[\r\n\u2028\u2029]+/g, " ")}`;
  }).join("\n\n");
}

function showLessons(ctx: ExtensionContext, fires: Fire[], type: "info" | "warning"): void {
  if (fires.length) ctx.ui.notify(`Athanor reminder\n\n${describe(fires)}`, type);
}
