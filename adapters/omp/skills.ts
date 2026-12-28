import { extname } from "node:path";
import type { ExtensionAPI, ExtensionContext, ToolCallEvent } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import type { Action } from "./actions.ts";
import { lessonHints, lessonSessionId } from "./project.ts";

const keys = ["extensions", "stages", "commands", "specialties", "projects"] as const;
type Selectors = Partial<Record<typeof keys[number], string[]>>;
type Skill = ExtensionContext["skills"][number];
export type Contacts = { projects: Set<string>; stages: Set<string> };

/** OMP exposes the live registry (including collision-resolved names), but not custom frontmatter. */
async function selectors(skill: Skill): Promise<Selectors | undefined> {
  // The name is the only file-supplied value that may enter a hint. Never interpolate a description or body.
  if (!/^[\w.-]+(?:[:/][\w.-]+)*$/.test(skill.name)) return;

  let raw: unknown;
  try {
    const header = await Bun.file(skill.filePath).slice(0, 65_536).text();
    const source = /^\uFEFF?---[ \t]*\r?\n([\s\S]*?)\r?\n---[ \t]*(?:\r?\n|$)/.exec(header);
    if (!source) return;

    raw = Bun.YAML.parse(source[1]);
  } catch {
    // An unreadable or malformed skill must not interrupt lesson checks for the entire session.
    return;
  }
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return;

  const data = raw as Record<string, unknown>;
  if (data.hide || data["disable-model-invocation"] || data.disableModelInvocation) return;

  const result: Selectors = {};
  for (const key of keys) {
    const values = selectorValues(key, data[key]);
    if (values.length) result[key] = values;
  }
  if (Object.keys(result).length) return result;
}

function selectorValues(key: keyof Selectors, items: unknown): string[] {
  if (!Array.isArray(items)) return [];

  const values = [];
  for (const item of items) {
    if (typeof item !== "string") continue;
    const value = item.trim();
    if (!value) continue;
    values.push(key === "extensions" ? `.${value.replace(/^\./, "").toLowerCase()}` : value);
  }
  return values;
}

function matchesCommand(command: string, event: ToolCallEvent, actions: Action[]) {
  if (command === event.toolName) return true;
  if (event.toolName !== "bash") return false;

  // Literal words, not a skill-supplied regular expression. Include quoted SSH commands.
  const words = command.split(/\s+/);
  for (const part of actions[0].text.split(/[;&|()\n'"]+/)) {
    const args = part.trim().split(/\s+/, words.length);
    if (words.every((word, index) => word === args[index])) return true;
  }
  return false;
}

function matcher(ctx: ExtensionContext, event: ToolCallEvent, actions: Action[], contacts: Contacts) {
  const { specialty, stage } = lessonHints(ctx);
  const extensions = new Set<string>();
  for (const action of actions) {
    if (action.named && !action.path.endsWith("/")) extensions.add(extname(action.path).toLowerCase());
  }

  return (spec: Selectors) => {
    if (specialty && spec.specialties?.includes(specialty)) return true;
    if (spec.stages?.some(value => value === stage || contacts.stages.has(value))) return true;
    if (spec.projects?.some(value => contacts.projects.has(value))) return true;
    if (spec.extensions?.some(value => extensions.has(value))) return true;
    return spec.commands?.some(value => matchesCommand(value, event, actions));
  };
}

/** Replace on session selection. OMP clears extension visibility overrides when switching sessions. */
export async function discoverSkills(ctx: ExtensionContext, pi: ExtensionAPI) {
  // Children inherit hideSkill as hide=true. Explicit file-level suppression still wins in selectors().
  const skills = ctx.skills.filter(skill => !skill.hide || ctx.agent.kind === "sub");
  const specs = await Promise.all(skills.map(selectors));
  const active = new Map<string, Selectors>();
  for (const [index, skill] of skills.entries()) {
    const spec = specs[index];
    if (!spec) continue;

    if (!skill.hide) await ctx.hideSkill(skill.name);
    active.set(skill.name, spec);
  }

  if (!active.size) return;

  const announced = new Map<string, Set<string>>();
  return (agent: ExtensionContext, event: ToolCallEvent, actions: Action[], contacts: Contacts) => {
    const key = `athanor.skills:${lessonSessionId(agent)}`;
    let seen = announced.get(key);
    if (!seen) {
      seen = new Set<string>();
      for (const entry of agent.sessionManager.getEntries()) {
        if (entry.type !== "custom" || entry.customType !== key) continue;
        if (typeof entry.data === "string" && active.has(entry.data)) seen.add(entry.data);
      }
      announced.set(key, seen);
    }

    if (seen.size === active.size) return;

    const matches = matcher(agent, event, actions, contacts);
    const lines = [];
    for (const [name, spec] of active) {
      if (seen.has(name) || !matches(spec)) continue;

      seen.add(name);
      pi.appendEntry(key, name);
      lines.push(`Skill available for this surface: ${name} — read skill://${name}`);
    }
    return lines.join("\n");
  };
}

export type SkillHints = Awaited<ReturnType<typeof discoverSkills>>;
