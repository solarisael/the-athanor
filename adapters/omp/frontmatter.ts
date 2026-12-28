import type { ExtensionContext } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import { stat } from "node:fs/promises";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { specialty, workStage } from "../core/src/inputs.ts";

/** Optional metadata must never interrupt context preparation or lesson checks. */
export async function frontmatter(path: string): Promise<Record<string, unknown> | undefined> {
  try {
    if (!(await stat(path)).isFile()) return;
    const header = await Bun.file(path).slice(0, 65_536).text();
    const source = /^\uFEFF?---[ \t]*\r?\n([\s\S]*?)\r?\n---[ \t]*(?:\r?\n|$)/.exec(header);
    if (!source) return;

    const raw: unknown = Bun.YAML.parse(source[1]);
    if (raw && typeof raw === "object" && !Array.isArray(raw)) return raw as Record<string, unknown>;
  } catch {
    return;
  }
}

// OMP searches only the nearest project agents directory, then the user profile.
async function definition(cwd: string, file: string, user: string) {
  for (let dir = resolve(cwd); ; dir = dirname(dir)) {
    const agents = join(dir, ".omp", "agents");
    if ((await stat(agents).catch(() => undefined))?.isDirectory()) {
      const local = join(agents, file);
      if (await Bun.file(local).exists()) return local;
      break;
    }
    if (dirname(dir) === dir) break;
  }
  return join(user, "agents", file);
}

async function readHints(cwd: string, name: string, user: string) {
  const path = await definition(cwd, `${name}.md`, user);
  const data = await frontmatter(path);
  return {
    specialty: specialty.safeParse(data?.specialty).data,
    stage: workStage.safeParse(data?.stage).data,
  };
}

/** Advisors can share a runner with Main. Resolve each definition once per session selection. */
export class AgentHints {
  readonly #cache = new Map<string, ReturnType<typeof readHints>>();

  constructor(private readonly user = process.env.PI_CODING_AGENT_DIR || join(homedir(), ".omp", "agent")) {}

  clear() {
    this.#cache.clear();
  }

  get({ agent, cwd }: Pick<ExtensionContext, "agent" | "cwd">) {
    if (agent.kind !== "sub" || !/^[\w-][\w.-]*$/.test(agent.name)) return;
    const key = join(cwd, agent.name);
    let result = this.#cache.get(key);
    if (!result) {
      result = readHints(cwd, agent.name, this.user);
      this.#cache.set(key, result);
    }
    return result;
  }
}
