// Preflight check for OMP's task.agentAccountPools before a dispatch returns
// ok:true. In OMP 19.4.x, subagent model resolution checks credentials before
// createAgentSession binds the session's account pool, and runtime fallback
// does not recover from MissingApiKeyError (AuthFailed). Refusing here turns a
// 600ms silent worker death into an actionable refusal before spawn.

import { Database } from "bun:sqlite";
import { existsSync, readFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";

export interface AccountPoolPreflightOptions {
  agentDir?: string;
  nowMs?: number;
}

export interface PinnedAccountStatus {
  identityKey: string;
  state: string;
}

export interface AccountPoolPreflightFailure {
  ok: false;
  agent: string;
  provider: string;
  accounts: PinnedAccountStatus[];
  reason: string;
}

export type AccountPoolPreflightResult =
  | { ok: true }
  | AccountPoolPreflightFailure;

interface CredentialRow {
  id: number;
  disabled_cause: string | null;
  identity_key: string | null;
}

interface BlockRow {
  credential_id: number;
  blocked_until_ms: number;
}

export function resolveOmpAgentDir(override?: string): string {
  const explicit = override?.trim();

  if (explicit) return explicit;

  const envDir = process.env.PI_CODING_AGENT_DIR?.trim();

  if (envDir) return envDir;

  return path.join(os.homedir(), ".omp", "agent");
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return value && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function stringList(value: unknown): string[] {
  if (typeof value === "string") {
    const trimmed = value.trim();

    return trimmed ? [trimmed] : [];
  }

  if (!Array.isArray(value)) return [];

  return value
    .filter((entry): entry is string => typeof entry === "string")
    .map((entry) => entry.trim())
    .filter(Boolean);
}

function readYamlFile(filePath: string): Record<string, unknown> | null {
  if (!existsSync(filePath)) return null;

  try {
    const raw = readFileSync(filePath, "utf8");

    return asRecord(Bun.YAML.parse(raw));
  } catch {
    return null;
  }
}

function readAgentFrontmatterModels(agentDir: string, agentName: string): string[] {
  const filePath = path.join(agentDir, "agents", `${agentName}.md`);

  if (!existsSync(filePath)) return [];

  try {
    const raw = readFileSync(filePath, "utf8");
    const match = /^---\r?\n([\s\S]*?)\r?\n---/.exec(raw);

    if (!match) return [];

    const parsed = asRecord(Bun.YAML.parse(match[1]));

    return stringList(parsed?.model);
  } catch {
    return [];
  }
}

function providerFromModelSelector(selector: string, modelRoles: Record<string, unknown>): string | null {
  const trimmed = selector.trim();

  if (!trimmed) return null;

  let candidate = trimmed;

  if (candidate.startsWith("@") || candidate.startsWith("pi/")) {
    const roleSpec = candidate.startsWith("@") ? candidate.slice(1) : candidate.slice(3);
    const roleName = roleSpec.split(":")[0]?.trim();

    if (!roleName) return null;

    const mapped = modelRoles[roleName];

    if (typeof mapped !== "string" || !mapped.trim()) return null;

    candidate = mapped.trim();
  }

  const slash = candidate.indexOf("/");

  if (slash <= 0) return null;

  return candidate.slice(0, slash).trim() || null;
}

function firstModelProvider(
  agentDir: string,
  agentName: string,
  config: Record<string, unknown>,
): string | null {
  const task = asRecord(config.task);
  const overrides = asRecord(task?.agentModelOverrides);
  const modelRoles = asRecord(config.modelRoles) ?? {};
  const overrideModels = stringList(overrides?.[agentName]);
  const models = overrideModels.length > 0
    ? overrideModels
    : readAgentFrontmatterModels(agentDir, agentName);

  if (models.length === 0) return null;

  return providerFromModelSelector(models[0], modelRoles);
}

function sanitizeLabel(value: string): string {
  return value.replace(/[\r\n\t\x00-\x1f\x7f]/g, " ").trim() || "(unnamed account)";
}

function summarizeDisabledCause(raw: string): string {
  const clean = raw.replace(/[\r\n\t\x00-\x1f\x7f]+/g, " ").replace(/\s+/g, " ").trim();
  const jsonStart = clean.indexOf("{");

  if (jsonStart !== -1) {
    try {
      const parsed = JSON.parse(clean.slice(jsonStart)) as Record<string, unknown>;
      const nested = asRecord(parsed.error);
      const code = typeof nested?.code === "string"
        ? nested.code
        : typeof parsed.error === "string"
          ? parsed.error
          : "";
      const message = typeof nested?.message === "string"
        ? nested.message
        : typeof parsed.error_description === "string"
          ? parsed.error_description
          : "";
      const parts = [code, message].map((part) => part.trim()).filter(Boolean);

      if (parts.length > 0) return `disabled (${parts.join(": ")})`;
    } catch {
      // Fall through to bounded plain summary.
    }
  }

  const clipped = clean.length > 160 ? `${clean.slice(0, 157)}...` : clean;

  return `disabled (${clipped})`;
}

function inspectProviderPool(
  dbPath: string,
  provider: string,
  pinnedKeys: string[],
  nowMs: number,
): PinnedAccountStatus[] | null {
  if (pinnedKeys.length === 0) {
    return [{ identityKey: "(empty pool)", state: "empty account pool" }];
  }

  if (!existsSync(dbPath)) {
    return pinnedKeys.map((key) => ({
      identityKey: sanitizeLabel(key),
      state: "missing (credential store agent.db not found)",
    }));
  }

  let db: Database | null = null;

  try {
    db = new Database(dbPath, { readonly: true });
    const rows = db
      .query<CredentialRow, [string]>(
        "SELECT id, disabled_cause, identity_key FROM auth_credentials WHERE provider = ? AND credential_type = 'oauth'",
      )
      .all(provider);

    const blocks = new Map<number, number>();

    try {
      const blockRows = db
        .query<BlockRow, [string, string, number]>(
          "SELECT credential_id, MAX(blocked_until_ms) AS blocked_until_ms FROM auth_credential_blocks WHERE provider_key IN (?, ?) AND blocked_until_ms > ? GROUP BY credential_id",
        )
        .all(`${provider}:oauth`, provider, nowMs);

      for (const row of blockRows) blocks.set(row.credential_id, row.blocked_until_ms);
    } catch {
      // Older agent.db schemas may omit auth_credential_blocks; active rows stay usable.
    }

    const unusable: PinnedAccountStatus[] = [];

    for (const rawKey of pinnedKeys) {
      const label = sanitizeLabel(rawKey);
      const matching = rows.filter((row) => row.identity_key === rawKey);

      if (matching.length === 0) {
        unusable.push({ identityKey: label, state: "missing (not logged in)" });
        continue;
      }

      const active = matching.filter((row) => !row.disabled_cause || !row.disabled_cause.trim());

      if (active.length === 0) {
        unusable.push({
          identityKey: label,
          state: summarizeDisabledCause(matching[0].disabled_cause ?? "disabled"),
        });
        continue;
      }

      const unblocked = active.some((row) => !blocks.has(row.id));

      if (unblocked) return null;

      const earliestUntil = Math.min(...active.map((row) => blocks.get(row.id) ?? Infinity));
      const untilIso = Number.isFinite(earliestUntil) ? new Date(earliestUntil).toISOString() : "later";
      unusable.push({ identityKey: label, state: `blocked until ${untilIso}` });
    }

    return unusable;
  } catch {
    // Do not refuse dispatch when the local sqlite file cannot be inspected
    // (for example, an unrelated test sandbox); only refuse on verified dead pins.
    return null;
  } finally {
    db?.close();
  }
}

export function checkAgentAccountPool(
  agentName: string,
  options: AccountPoolPreflightOptions = {},
): AccountPoolPreflightResult {
  const normalizedAgent = agentName.trim();

  if (!normalizedAgent) return { ok: true };

  const agentDir = resolveOmpAgentDir(options.agentDir);
  const config = readYamlFile(path.join(agentDir, "config.yml"));

  if (!config) return { ok: true };

  const task = asRecord(config.task);
  const pools = asRecord(task?.agentAccountPools);
  const agentPools = asRecord(pools?.[normalizedAgent]);

  if (!agentPools) return { ok: true };

  const pinnedProviders = Object.entries(agentPools).filter(([, value]) => Array.isArray(value));

  if (pinnedProviders.length === 0) return { ok: true };

  const primaryProvider = firstModelProvider(agentDir, normalizedAgent, config);
  const targetProviders = primaryProvider && Object.prototype.hasOwnProperty.call(agentPools, primaryProvider)
    ? [[primaryProvider, agentPools[primaryProvider]] as const]
    : primaryProvider
      ? []
      : pinnedProviders;

  if (targetProviders.length === 0) return { ok: true };

  const dbPath = path.join(agentDir, "agent.db");
  const nowMs = options.nowMs ?? Date.now();

  for (const [provider, rawList] of targetProviders) {
    const pinnedKeys = stringList(rawList);
    const unusable = inspectProviderPool(dbPath, provider, pinnedKeys, nowMs);

    if (!unusable) continue;

    const accountList = unusable
      .map((entry) => `${entry.identityKey} [${entry.state}]`)
      .join("; ");
    const reason = [
      `Dispatch refused before spawn: agent "${normalizedAgent}" is pinned to unusable "${provider}" OAuth account(s): ${accountList}.`,
      `Repair: log in again for "${provider}", or remove the pin under task.agentAccountPools.${normalizedAgent}.${provider} in config.yml.`,
    ].join(" ");

    return {
      ok: false,
      agent: normalizedAgent,
      provider,
      accounts: unusable,
      reason,
    };
  }

  return { ok: true };
}
