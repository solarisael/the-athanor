// Generates OMP agent definition files from portable Git spell specs
// (`spells/<id>/spell.json`) and House/room PostgreSQL `spell_tier_chains`
// bindings (issue #44, Layer 1). Never hardcodes provider or model identifiers
// in repository files; concrete chains are injected at generation time.
import {
  existsSync,
  mkdirSync,
  readFileSync,
  realpathSync,
  renameSync,
  statSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";

export interface SpellRoleDefinition {
  tier: string;
  tools: readonly string[];
  promptFile: string;
  unit?: string;
  maxFindingsPerTarget?: number;
  description?: string;
}

export interface PortableSpellSpec {
  id: string;
  version: string;
  class: "map-reduce" | "stateful-workflow";
  purpose: string;
  roles: Record<string, SpellRoleDefinition>;
}

export interface ResolvedTierChain {
  tier: string;
  scope: string;
  chain: readonly string[];
  strictModels: boolean;
}

export interface ValidatedSpellRole {
  roleName: string;
  tier: string;
  scope: string;
  chain: string[];
  strictModels: boolean;
  tools: string[];
  promptPath: string;
  promptBody: string;
}

export interface GeneratedSpellAgent {
  role: string;
  agentName: string;
  fileName: string;
  tier: string;
  scope: string;
  chain: string[];
  strictModels: boolean;
  tools: string[];
  content: string;
}

const SLUG_RE = /^[a-z0-9]+(?:-[a-z0-9]+)*$/;
const TOOL_NAME_RE = /^[a-z][a-z0-9_-]*$/;

/**
 * Explicit allowlist of known read-only built-in OMP tools permitted for
 * `map-reduce` spell roles. Any tool outside this allowlist is refused.
 */
export const MAP_REDUCE_READ_ONLY_TOOLS: ReadonlySet<string> = new Set([
  "read",
  "grep",
  "glob",
  "find",
  "ls",
]);

function yamlString(value: string): string {
  return JSON.stringify(value);
}

function yamlStringArray(values: readonly string[]): string {
  return `[${values.map(yamlString).join(", ")}]`;
}

/**
 * Resolves `promptFile` inside `spellDir` using canonical (`realpathSync`)
 * containment so symlinks and relative traversals cannot escape `spellDir`.
 */
export function resolveContainedPromptPath(spellDir: string, promptFile: string): string {
  if (typeof promptFile !== "string" || !promptFile.trim()) {
    throw new Error("Role promptFile must be a non-empty relative path");
  }
  if (path.isAbsolute(promptFile)) {
    throw new Error(`Prompt file must be relative to spellDir: ${promptFile}`);
  }
  const canonicalRoot = realpathSync(path.resolve(spellDir));
  const candidate = path.resolve(canonicalRoot, promptFile);
  if (!existsSync(candidate)) {
    throw new Error(`Prompt file missing: ${promptFile}`);
  }
  const canonicalTarget = realpathSync(candidate);
  const rel = path.relative(canonicalRoot, canonicalTarget);
  if (!rel || rel === ".." || rel.startsWith(`..${path.sep}`) || path.isAbsolute(rel)) {
    throw new Error(`Prompt file escapes canonical spellDir: ${promptFile}`);
  }
  if (!statSync(canonicalTarget).isFile()) {
    throw new Error(`Prompt path is not a regular file: ${promptFile}`);
  }
  return canonicalTarget;
}

export function validatePortableTier(tier: string, roleName: string): void {
  if (typeof tier !== "string" || !tier || tier.includes("/") || tier.includes(":") || !SLUG_RE.test(tier)) {
    throw new Error(
      `Role '${roleName}' must declare a portable kebab-case tier slug (got '${String(tier)}')`,
    );
  }
}

export function validateTierChainModels(chain: readonly string[], tier: string): string[] {
  if (!Array.isArray(chain) || chain.length === 0) {
    throw new Error(`Tier '${tier}' chain must contain at least one concrete model identifier`);
  }
  const seen = new Set<string>();
  const out: string[] = [];
  for (const raw of chain) {
    const model = typeof raw === "string" ? raw.trim() : "";
    if (!model || model !== raw || /\s/.test(model)) {
      throw new Error(`Tier '${tier}' contains invalid model identifier '${String(raw)}'`);
    }
    if (seen.has(model)) {
      throw new Error(`Tier '${tier}' contains duplicate model identifier '${model}'`);
    }
    seen.add(model);
    out.push(model);
  }
  return out;
}

export function validateRoleTools(
  spellClass: PortableSpellSpec["class"],
  roleName: string,
  rawTools: readonly string[],
): string[] {
  if (!Array.isArray(rawTools) || rawTools.length === 0) {
    throw new Error(`Role '${roleName}' must declare at least one tool`);
  }
  const seen = new Set<string>();
  const tools: string[] = [];
  for (const raw of rawTools) {
    if (typeof raw !== "string" || raw !== raw.trim() || !raw || !TOOL_NAME_RE.test(raw)) {
      throw new Error(`Role '${roleName}' contains invalid tool name '${String(raw)}'`);
    }
    if (seen.has(raw)) {
      throw new Error(`Role '${roleName}' contains duplicate tool name '${raw}'`);
    }
    seen.add(raw);
    tools.push(raw);
  }
  if (spellClass === "map-reduce") {
    const disallowed = tools.filter((t) => !MAP_REDUCE_READ_ONLY_TOOLS.has(t));
    if (disallowed.length > 0) {
      throw new Error(
        `Map-reduce role '${roleName}' must use only known read-only tools (${[...MAP_REDUCE_READ_ONLY_TOOLS].join(", ")}); disallowed: ${disallowed.join(", ")}`,
      );
    }
  }
  return tools;
}

/**
 * Shared role validation used by both the OMP agent file generator and the
 * live headless OMP executor so generated agents and direct `omp -p` runs
 * enforce identical slug, tier, read-only tool allowlist, model chain, and
 * canonical prompt containment checks.
 */
export function validateSpellRoleConfig(params: {
  spell: PortableSpellSpec;
  spellDir: string;
  roleName: string;
  role: SpellRoleDefinition;
  tierChain: ResolvedTierChain;
}): ValidatedSpellRole {
  const { spell, spellDir, roleName, role, tierChain } = params;
  if (!SLUG_RE.test(spell.id)) {
    throw new Error(`Invalid spell id '${spell.id}'`);
  }
  if (!SLUG_RE.test(roleName)) {
    throw new Error(`Invalid role name '${roleName}'`);
  }
  validatePortableTier(role.tier, roleName);
  if (tierChain.tier !== role.tier) {
    throw new Error(
      `Tier mismatch for role '${roleName}': spell requires '${role.tier}', got '${tierChain.tier}'`,
    );
  }
  const chain = validateTierChainModels(tierChain.chain, role.tier);
  const tools = validateRoleTools(spell.class, roleName, role.tools);
  const promptPath = resolveContainedPromptPath(spellDir, role.promptFile);
  const promptBody = readFileSync(promptPath, "utf8");
  if (!promptBody.trim()) {
    throw new Error(`Prompt body for role '${roleName}' must not be empty`);
  }
  return {
    roleName,
    tier: role.tier,
    scope: tierChain.scope,
    chain,
    strictModels: tierChain.strictModels,
    tools,
    promptPath,
    promptBody,
  };
}

/**
 * Renders one OMP agent markdown file from a portable spell role and its
 * resolved PostgreSQL tier-to-model chain using structured YAML frontmatter
 * encoding compatible with `@oh-my-pi/pi-coding-agent` (`parseAgent`).
 */
export function renderSpellAgentMarkdown(params: {
  spell: PortableSpellSpec;
  roleName: string;
  role: SpellRoleDefinition;
  tierChain: ResolvedTierChain;
  promptBody: string;
}): GeneratedSpellAgent {
  const { spell, roleName, role, tierChain, promptBody } = params;
  if (!SLUG_RE.test(spell.id)) {
    throw new Error(`Invalid spell id '${spell.id}'`);
  }
  if (!SLUG_RE.test(roleName)) {
    throw new Error(`Invalid role name '${roleName}'`);
  }
  validatePortableTier(role.tier, roleName);
  if (tierChain.tier !== role.tier) {
    throw new Error(
      `Tier mismatch for role '${roleName}': spell requires '${role.tier}', got '${tierChain.tier}'`,
    );
  }
  const chain = validateTierChainModels(tierChain.chain, role.tier);
  const tools = validateRoleTools(spell.class, roleName, role.tools);
  if (!promptBody.trim()) {
    throw new Error(`Prompt body for role '${roleName}' must not be empty`);
  }

  const agentName = `${spell.id}-${roleName}`;
  const description =
    role.description?.trim() ||
    `${spell.id} ${roleName} (tier ${role.tier}, scope ${tierChain.scope})`;

  const frontmatter = [
    "---",
    `name: ${yamlString(agentName)}`,
    `description: ${yamlString(description)}`,
    `tools: ${yamlStringArray(tools)}`,
    `model: ${yamlStringArray(chain)}`,
    `# Generated by Athanor #44 from spell=${spell.id}@${spell.version} tier=${role.tier} scope=${tierChain.scope} strictModels=${String(tierChain.strictModels)}`,
    "---",
    "",
  ].join("\n");

  const content = `${frontmatter}${promptBody.trimEnd()}\n`;
  return {
    role: roleName,
    agentName,
    fileName: `${agentName}.md`,
    tier: role.tier,
    scope: tierChain.scope,
    chain,
    strictModels: tierChain.strictModels,
    tools,
    content,
  };
}

/**
 * Generates OMP agent files for every role in `spells/<spellId>/spell.json`
 * using resolved `spell_tier_chains` bindings. When `outDir` is supplied,
 * writes each file atomically (`*.tmp` -> rename).
 */
export function generateSpellAgents(params: {
  spellDir: string;
  tierChains: Readonly<Record<string, ResolvedTierChain>>;
  outDir?: string;
}): GeneratedSpellAgent[] {
  const spellPath = path.join(params.spellDir, "spell.json");
  if (!existsSync(spellPath)) {
    throw new Error(`Spell spec not found: ${spellPath}`);
  }
  const spell = JSON.parse(readFileSync(spellPath, "utf8")) as PortableSpellSpec;
  const roleEntries = Object.entries(spell.roles ?? {});
  if (roleEntries.length === 0) {
    throw new Error(`Spell '${spell.id}' declares no roles`);
  }

  const generated: GeneratedSpellAgent[] = [];
  for (const [roleName, role] of roleEntries) {
    validatePortableTier(role.tier, roleName);
    const binding = params.tierChains[role.tier];
    if (!binding) {
      throw new Error(
        `Missing spell_tier_chains binding for tier '${role.tier}' required by ${spell.id}.${roleName}`,
      );
    }
    const validated = validateSpellRoleConfig({
      spell,
      spellDir: params.spellDir,
      roleName,
      role,
      tierChain: binding,
    });
    generated.push(
      renderSpellAgentMarkdown({
        spell,
        roleName,
        role,
        tierChain: {
          tier: validated.tier,
          scope: validated.scope,
          chain: validated.chain,
          strictModels: validated.strictModels,
        },
        promptBody: validated.promptBody,
      }),
    );
  }

  if (params.outDir) {
    mkdirSync(params.outDir, { recursive: true });
    for (const agent of generated) {
      const targetPath = path.join(params.outDir, agent.fileName);
      const tmpPath = `${targetPath}.${process.pid}.tmp`;
      writeFileSync(tmpPath, agent.content, "utf8");
      renameSync(tmpPath, targetPath);
    }
  }

  return generated;
}
