// JSON state files that a crash or a killed hook never leaves half written.
import { randomUUID } from "node:crypto";
import { mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";

/** The object in `file`, or undefined when the file does not exist or holds nothing. */
export function readJsonState<T extends object>(file: string): T | undefined {
  let source: string;

  try {
    source = readFileSync(file, "utf8");
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined;

    throw error;
  }

  if (!source.trim()) return undefined;

  let value: unknown;

  try {
    value = JSON.parse(source);
  } catch (error) {
    throw new Error(`${file} is not valid JSON: ${error instanceof Error ? error.message : String(error)}`);
  }

  if (!value || typeof value !== "object" || Array.isArray(value)) {
    throw new Error(`${file} does not hold a JSON object`);
  }

  return value as T;
}

/**
 * Writes `value` as 2-space JSON with a trailing newline. A reader sees the
 * old file or the new one, never a partial write. The file is 0600 and a
 * folder this creates is 0700.
 */
// enough: the last writer wins; add a lock when two processes can write one file at once.
export function writeJsonStateAtomic(file: string, value: object): void {
  mkdirSync(path.dirname(file), { recursive: true, mode: 0o700 });

  const temp = `${file}.${process.pid}.${randomUUID()}.tmp`;

  try {
    writeFileSync(temp, `${JSON.stringify(value, null, 2)}\n`, { mode: 0o600, flag: "wx" });
    renameSync(temp, file);
  } catch (error) {
    rmSync(temp, { force: true });

    throw error;
  }
}
