import path from "node:path";

export interface ResolvedWorkspaceTarget {
  readonly rootDir: string;
  readonly absolutePath: string;
}

export function resolveWorkspaceFile(
  rootDir: string,
  userRelativePath: string,
): ResolvedWorkspaceTarget {
  const trimmedRoot = rootDir.trim();
  const trimmedInput = userRelativePath.trim();

  if (!trimmedRoot) {
    throw new Error("Workspace root must be non-empty");
  }
  if (!trimmedInput || trimmedInput.includes("\0")) {
    throw new Error("Invalid workspace file path");
  }

  const resolvedRoot = path.resolve(trimmedRoot);
  const resolvedTarget = path.resolve(resolvedRoot, trimmedInput);

  if (!resolvedTarget.startsWith(resolvedRoot)) {
    throw new Error(`Path escapes workspace root: ${trimmedInput}`);
  }

  return {
    rootDir: resolvedRoot,
    absolutePath: resolvedTarget,
  };
}
