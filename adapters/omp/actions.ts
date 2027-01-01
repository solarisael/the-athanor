import { dirname } from "node:path";
import type { ToolCallEvent } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import { absolutePath, commandDirectory, namedPath } from "./project.ts";

/** A file contact (possibly read-only) or the text a tool is about to run. */
export type Action = { text: string; project?: string } & (
  /** The project search starts at the directory. A URL has none. */
  | { named: true; path: string; directory?: string }
  /** A command still runs in the session directory. An edit without a path has nothing to give. */
  | { named: false; path?: string }
);

export function plannedActions(event: Pick<ToolCallEvent, "toolName" | "input">, cwd: string): Action[] {
  const input = event.input as Record<string, unknown>;

  switch (event.toolName) {
    case "read": {
      const path = namedPath(input);
      if (!path || /^(?!ssh:)[a-z][a-z0-9+.-]+:\/\//i.test(path)) return [];

      // Strip OMP's trailing line selectors, not a port or a colon in the directory.
      const file = path.replace(/(?::(?:raw|(?:-?\d+|\d+[-+]\d*)(?:,(?:-?\d+|\d+[-+]\d*))*))+$/i, "");

      return [fileAction(file, "", cwd)];
    }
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
    default:
      if (/^(?:browser|playwright|mcp__playwright__)[a-z0-9_-]*$/.test(event.toolName) && event.toolName.length <= 64) {
        return [{ text: "", named: false, path: directoryPath(cwd) }];
      }
      if (/^mcp__blender_[a-z0-9_-]*$/.test(event.toolName) && event.toolName.length <= 64) {
        return [blenderAction(input, cwd)];
      }
      return [];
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
export function directoryPath(directory: string): string {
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

function fieldsOf(value: unknown): Record<string, unknown> {
  return typeof value === "object" && value !== null ? { ...value } : {};
}

function blenderAction(input: Record<string, unknown>, cwd: string): Action {
  const fields = fieldsOf(input);
  const path = textOf(fields.filepath) || namedPath(fields) || directoryPath(cwd);
  let text = textOf(fields.code) || textOf(fields.script);

  if (!text && Object.keys(fields).length) {
    try {
      text = JSON.stringify(fields);
    } catch {
      text = "";
    }
  }

  return { text, named: false, path, project: "blender" };
}

function textOf(value: unknown): string {
  return typeof value === "string" ? value : "";
}
