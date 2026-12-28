import type { ToolResultEvent } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import { absolutePath, namedPath } from "./project.ts";
import { plannedActions } from "./actions.ts";

type Snapshot = { source?: string; before?: string };
type Fields = Record<string, unknown>;

function fields(value: unknown): Fields {
  return value && typeof value === "object" ? value as Fields : {};
}

function text(value: unknown) {
  return typeof value === "string" ? value : undefined;
}

/** An AST preview is not a mutation. OMP returns the actual file list when resolve applies it. */
function* astPaths(tool: unknown, result: Fields) {
  if (tool === "resolve" && result.action === "apply" && result.sourceToolName === "ast_edit") {
    result = fields(result.sourceResultDetails);
  } else if (tool !== "ast_edit") return;

  if (result.applied === true && Array.isArray(result.files)) {
    for (const path of result.files) yield text(path);
  }
}

type AddFile = (name: string | undefined, snapshot?: Snapshot) => void;

/** Prefer the edit engine's snapshots and final paths, including successful parts of a mixed result. */
function edits(event: ToolResultEvent, cwd: string, details: Fields, add: AddFile) {
  if (Array.isArray(details.perFileResults)) {
    for (const entry of details.perFileResults) {
      const file = fields(entry);

      if (file.isError || file.op === "delete") continue;

      add(text(file.move) ?? text(file.path), { source: text(file.newText), before: text(file.oldText) });
    }
    return;
  }

  if (event.isError || details.op === "delete") return;

  const path = text(details.move) ?? text(details.path);
  const snapshot = { source: text(details.newText), before: text(details.oldText) };

  if (path) return add(path, snapshot);

  const actions = plannedActions(event, cwd);

  for (const action of actions) add(action.path, actions.length === 1 ? snapshot : undefined);
}

export function editedFiles(event: ToolResultEvent, cwd: string) {
  const files = new Map<string, Snapshot>();
  const details = fields(event.details);
  const add: AddFile = (name, snapshot = {}) => {
    if (!name || !/\.(?:rs|[cm]?[tj]s|[tj]sx|py)$/i.test(name)) return;

    const path = absolutePath(name, cwd) ?? name;
    const first = files.get(path);

    files.set(path, first ? { before: first.before, source: snapshot.source } : snapshot);
  };

  if (event.toolName === "edit") edits(event, cwd, details, add);
  else if (!event.isError && event.toolName === "write") {
    const name = text(details.resolvedPath) ?? namedPath(event.input);
    // A remote write cannot be reopened locally. The write input, unlike an edit hunk, is complete.
    const source = name && !absolutePath(name, cwd) ? text(event.input.content) : undefined;

    add(name, { source });
  } else if (event.toolName === "bash" && Array.isArray(details.toolCommands)) {
    for (const entry of details.toolCommands) {
      const { tool, mode, exitCode, inner } = fields(entry);

      if (mode !== "execute" || exitCode !== 0) continue;

      for (const path of astPaths(tool, fields(inner))) add(path);
    }
  } else if (!event.isError) {
    for (const path of astPaths(event.toolName, details)) add(path);
  }

  return files;
}
