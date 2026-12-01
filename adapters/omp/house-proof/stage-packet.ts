import { readFile, realpath, stat } from "node:fs/promises";
import path from "node:path";
import type { HostBinding } from "./host.ts";
import { requestOrgan } from "./organ.ts";

type Query = Record<string, unknown> & { type: string; ids: number[] };
type Page = { source: string; query: Query };

// Leave time in OMP's 30 s task hook for reservation and, on failure, release.
const PACK_TIMEOUT_MS = 12_000;
const PARALLEL_PAGES = 4;

function object(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function exactQuery(value: unknown): value is Query {
  return object(value) && typeof value.type === "string" && value.type.trim() !== ""
    && Array.isArray(value.ids) && value.ids.length > 0
    && value.ids.every((id) => Number.isSafeInteger(id) && id > 0);
}

async function stagePages(root: string, stage: string, signal: AbortSignal): Promise<Page[]> {
  if (!/^[a-z][a-z0-9-]*$/.test(stage)) throw new Error(`Invalid lesson stage: ${stage}`);
  const file = path.join(root, "lessons", `${stage}.jsonl`);
  const physical = await realpath(file);
  if (path.relative(file, physical) !== "" || !(await stat(physical)).isFile()) {
    throw new Error(`${file}: expected the project's regular stage file, not a link or special file`);
  }
  const bytes = await readFile(physical, { signal });
  let lines: string[];
  try {
    lines = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes).split("\n");
  } catch (cause) {
    throw new Error(`${file}: stage queries must be UTF-8`, { cause });
  }
  if (lines.at(-1) === "") lines.pop(); // A final newline terminates a query; an interior blank is not a query.
  if (!lines.length) throw new Error(`${file}: empty lesson stage`);

  const seen = new Set<string>();
  return lines.map((line, index) => {
    const source = `${file}:${index + 1}`;
    let query: unknown;
    try {
      query = JSON.parse(line);
    } catch (cause) {
      throw new Error(`${source}: invalid JSON lesson query`, { cause });
    }
    if (!exactQuery(query)) throw new Error(`${source}: expected a lesson family and nonempty positive integer IDs`);
    for (const id of query.ids) {
      const key = `${query.type}#${id}`;
      if (seen.has(key)) throw new Error(`${source}: repeated ${key} in this stage`);
      seen.add(key);
    }
    return { source, query };
  });
}

function markedIncomplete(value: Record<string, unknown>): boolean {
  return (value.complete !== undefined && value.complete !== true)
    || (value.clipped !== undefined && value.clipped !== false)
    || (value.partial !== undefined && value.partial !== false)
    || (value.truncated !== undefined && value.truncated !== false);
}

async function loadPage(binding: HostBinding, { source, query }: Page, signal: AbortSignal): Promise<Map<string, string>> {
  let page: Record<string, unknown>;
  try {
    // Read the authenticated registry result directly. The shell/tool display is a preview, not a body source.
    page = await requestOrgan(binding, "lesson_query", query, { signal });
  } catch (cause) {
    throw new Error(`${source}: lesson query failed: ${cause instanceof Error ? cause.message : String(cause)}`, { cause });
  }
  if (page.ok !== true || page.type !== query.type || markedIncomplete(page) || !Array.isArray(page.lessons)) {
    throw new Error(`${source}: expected a complete successful ${query.type} lesson page`);
  }
  const missing = new Set(query.ids);
  const rows = new Map<string, string>();
  for (const row of page.lessons) {
    if (!object(row) || row.type !== query.type || typeof row.id !== "number" || !missing.delete(row.id)) {
      throw new Error(`${source}: unexpected family, ID or duplicate in the ${query.type} result`);
    }
    const key = `${query.type}#${row.id}`;
    if (markedIncomplete(row) || typeof row.title !== "string" || !row.title.trim()
      || typeof row.lesson !== "string" || !row.lesson.trim()
      || (row.proofPattern != null && typeof row.proofPattern !== "string")) {
      throw new Error(`${source}: incomplete ${key} title, body or proof pattern`);
    }
    const proof = row.proofPattern ? `\n\nProof pattern: ${row.proofPattern}` : "";
    rows.set(key, `[Lesson ${key}] ${row.title}\n${row.lesson}${proof}`);
  }
  if (missing.size) throw new Error(`${source}: missing ${query.type} lesson IDs: ${[...missing].join(", ")}`);
  return rows;
}

/** The admission door binds the project and stages; only their manifests can select the required lesson IDs. */
export async function materializeStagePacket(binding: HostBinding, projectRoot: string, stages: readonly string[], signal?: AbortSignal): Promise<string> {
  if (!path.isAbsolute(projectRoot)) throw new Error("A project lesson packet requires an absolute project root");
  if (!stages.length || new Set(stages).size !== stages.length) throw new Error("A project lesson packet requires distinct, nonempty stages");
  const timeout = AbortSignal.timeout(PACK_TIMEOUT_MS);
  const deadline = signal ? AbortSignal.any([signal, timeout]) : timeout;
  const root = await realpath(projectRoot);
  const pages = (await Promise.all(stages.map((stage) => stagePages(root, stage, deadline)))).flat();
  const packet = new Map<string, string>();
  for (let first = 0; first < pages.length; first += PARALLEL_PAGES) {
    const batch = pages.slice(first, first + PARALLEL_PAGES);
    const results = await Promise.all(batch.map((entry) => loadPage(binding, entry, deadline)));
    for (const [index, rows] of results.entries()) {
      const { source, query } = batch[index]!;
      for (const id of query.ids) {
        const key = `${query.type}#${id}`;
        const body = rows.get(key)!; // loadPage verified this exact family/ID set.
        const prior = packet.get(key);
        if (prior !== undefined && prior !== body) throw new Error(`${source}: ${key} changed while assembling the project packet`);
        packet.set(key, body);
      }
    }
  }
  return [`Project stage lessons for ${root} (${stages.join(", ")}). These lessons do not widen the assignment.`, ...packet.values()].join("\n\n");
}
