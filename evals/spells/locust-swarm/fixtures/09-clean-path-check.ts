import path from "node:path";

export interface ContainedPathResult {
  readonly rootDir: string;
  readonly relativePath: string;
  readonly absolutePath: string;
}

export function resolveContainedPath(
  rootDir: string,
  userRelativePath: string,
): ContainedPathResult {
  const trimmedRoot = rootDir.trim();
  const trimmedInput = userRelativePath.trim();

  if (!trimmedRoot) {
    throw new Error("Root directory must be non-empty");
  }
  if (!trimmedInput || trimmedInput.includes("\0")) {
    throw new Error("Invalid relative path");
  }

  const resolvedRoot = path.resolve(trimmedRoot);
  const resolvedTarget = path.resolve(resolvedRoot, trimmedInput);
  const relativePath = path.relative(resolvedRoot, resolvedTarget);

  const escapesRoot =
    relativePath === ".." ||
    relativePath.startsWith(`..${path.sep}`) ||
    path.isAbsolute(relativePath);

  if (escapesRoot) {
    throw new Error(`Path escapes root directory: ${trimmedInput}`);
  }

  return {
    rootDir: resolvedRoot,
    relativePath,
    absolutePath: resolvedTarget,
  };
}
