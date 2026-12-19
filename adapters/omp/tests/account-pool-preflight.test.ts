import { Database } from "bun:sqlite";
import { afterEach, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";

import { checkAgentAccountPool } from "../house-proof/account-pool-preflight.ts";

const tempDirs: string[] = [];

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();

    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

function createSandbox(): string {
  const dir = mkdtempSync(path.join(os.tmpdir(), "athanor-account-pool-"));
  tempDirs.push(dir);
  mkdirSync(path.join(dir, "agents"), { recursive: true });

  return dir;
}

function initAuthDb(dir: string): Database {
  const db = new Database(path.join(dir, "agent.db"));
  db.exec(`
    CREATE TABLE auth_credentials (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      provider TEXT NOT NULL,
      credential_type TEXT NOT NULL,
      data TEXT NOT NULL,
      disabled_cause TEXT DEFAULT NULL,
      identity_key TEXT DEFAULT NULL
    );
    CREATE TABLE auth_credential_blocks (
      credential_id INTEGER NOT NULL,
      provider_key TEXT NOT NULL,
      block_scope TEXT NOT NULL DEFAULT '',
      blocked_until_ms INTEGER NOT NULL,
      updated_at INTEGER NOT NULL,
      PRIMARY KEY (credential_id, provider_key, block_scope)
    );
  `);

  return db;
}

describe("checkAgentAccountPool", () => {
  test("refuses a pinned agent whose OAuth account is disabled even when another account for the same provider is healthy", () => {
    const dir = createSandbox();
    writeFileSync(
      path.join(dir, "config.yml"),
      [
        "modelRoles:",
        "  forja: openai-codex/gpt-6.2-sol:medium",
        "  advisor: anthropic/claude-opus-5-5:high",
        "task:",
        "  agentAccountPools:",
        "    forja-kitten:",
        "      openai-codex:",
        "        - email:dead@example.com|org:org-dead",
      ].join("\n"),
    );
    writeFileSync(
      path.join(dir, "agents", "forja-kitten.md"),
      [
        "---",
        "name: forja-kitten",
        'model: ["@forja", "@advisor"]',
        "---",
        "Body",
      ].join("\n"),
    );

    const db = initAuthDb(dir);

    try {
      db.query(
        "INSERT INTO auth_credentials (provider, credential_type, data, disabled_cause, identity_key) VALUES (?, ?, ?, ?, ?)",
      ).run(
        "openai-codex",
        "oauth",
        "{}",
        'oauth refresh failed: OAuthError: openai-codex token refresh failed: 401 {"error": {"message": "Your session has ended. Please log in again.", "code": "refresh_token_invalidated"}}',
        "email:dead@example.com|org:org-dead",
      );
      db.query(
        "INSERT INTO auth_credentials (provider, credential_type, data, disabled_cause, identity_key) VALUES (?, ?, ?, ?, ?)",
      ).run(
        "openai-codex",
        "oauth",
        "{}",
        null,
        "email:healthy@example.com|org:org-live",
      );
    } finally {
      db.close();
    }

    const result = checkAgentAccountPool("forja-kitten", { agentDir: dir });

    expect(result.ok).toBe(false);

    if (result.ok) throw new Error("expected refusal");

    expect(result.agent).toBe("forja-kitten");
    expect(result.provider).toBe("openai-codex");
    expect(result.accounts).toEqual([
      {
        identityKey: "email:dead@example.com|org:org-dead",
        state: "disabled (refresh_token_invalidated: Your session has ended. Please log in again.)",
      },
    ]);
    expect(result.reason).toContain("forja-kitten");
    expect(result.reason).toContain("openai-codex");
    expect(result.reason).toContain("email:dead@example.com|org:org-dead");
    expect(result.reason).toContain("refresh_token_invalidated");
    expect(result.reason).toContain("log in again");
    expect(result.reason).toContain("remove the pin");
  });

  test("refuses a pinned account that is absent from agent.db", () => {
    const dir = createSandbox();
    writeFileSync(
      path.join(dir, "config.yml"),
      [
        "modelRoles:",
        "  forja: openai-codex/gpt-6.2-sol:medium",
        "task:",
        "  agentAccountPools:",
        "    forja-kitten:",
        "      openai-codex:",
        "        - email:missing@example.com|org:org-missing",
      ].join("\n"),
    );
    writeFileSync(
      path.join(dir, "agents", "forja-kitten.md"),
      '---\nname: forja-kitten\nmodel: "@forja"\n---\n',
    );
    initAuthDb(dir).close();

    const result = checkAgentAccountPool("forja-kitten", { agentDir: dir });

    expect(result.ok).toBe(false);

    if (result.ok) throw new Error("expected refusal");

    expect(result.accounts[0].state).toContain("missing");
    expect(result.reason).toContain("email:missing@example.com|org:org-missing");
  });

  test("refuses a pinned account that is temporarily blocked, then passes after the block expires", () => {
    const dir = createSandbox();
    writeFileSync(
      path.join(dir, "config.yml"),
      [
        "modelRoles:",
        "  forja: openai-codex/gpt-6.2-sol:medium",
        "task:",
        "  agentAccountPools:",
        "    forja-kitten:",
        "      openai-codex:",
        "        - email:rate-limited@example.com|org:org-1",
      ].join("\n"),
    );
    writeFileSync(
      path.join(dir, "agents", "forja-kitten.md"),
      '---\nname: forja-kitten\nmodel: "@forja"\n---\n',
    );

    const db = initAuthDb(dir);

    try {
      const inserted = db
        .query(
          "INSERT INTO auth_credentials (provider, credential_type, data, disabled_cause, identity_key) VALUES (?, ?, ?, ?, ?)",
        )
        .run("openai-codex", "oauth", "{}", null, "email:rate-limited@example.com|org:org-1");
      db.query(
        "INSERT INTO auth_credential_blocks (credential_id, provider_key, block_scope, blocked_until_ms, updated_at) VALUES (?, ?, ?, ?, ?)",
      ).run(Number(inserted.lastInsertRowid), "openai-codex:oauth", "shared", 2_000_000, 1_000);
    } finally {
      db.close();
    }

    const blocked = checkAgentAccountPool("forja-kitten", { agentDir: dir, nowMs: 1_500_000 });
    const recovered = checkAgentAccountPool("forja-kitten", { agentDir: dir, nowMs: 2_500_000 });

    expect(blocked.ok).toBe(false);

    if (!blocked.ok) expect(blocked.accounts[0].state).toContain("blocked until");

    expect(recovered.ok).toBe(true);
  });

  test("passes when at least one pinned account in the pool is active, or when the agent has no pin", () => {
    const dir = createSandbox();
    writeFileSync(
      path.join(dir, "config.yml"),
      [
        "modelRoles:",
        "  forja: openai-codex/gpt-6.2-sol:medium",
        "task:",
        "  agentAccountPools:",
        "    forja-kitten:",
        "      openai-codex:",
        "        - email:dead@example.com|org:org-dead",
        "        - email:live@example.com|org:org-live",
      ].join("\n"),
    );
    writeFileSync(
      path.join(dir, "agents", "forja-kitten.md"),
      '---\nname: forja-kitten\nmodel: ["@forja"]\n---\n',
    );

    const db = initAuthDb(dir);

    try {
      db.query(
        "INSERT INTO auth_credentials (provider, credential_type, data, disabled_cause, identity_key) VALUES (?, ?, ?, ?, ?)",
      ).run("openai-codex", "oauth", "{}", "disabled", "email:dead@example.com|org:org-dead");
      db.query(
        "INSERT INTO auth_credentials (provider, credential_type, data, disabled_cause, identity_key) VALUES (?, ?, ?, ?, ?)",
      ).run("openai-codex", "oauth", "{}", null, "email:live@example.com|org:org-live");
    } finally {
      db.close();
    }

    expect(checkAgentAccountPool("forja-kitten", { agentDir: dir })).toEqual({ ok: true });
    expect(checkAgentAccountPool("fiel-dragonling", { agentDir: dir })).toEqual({ ok: true });
  });

  test("ignores a dead pin on another provider when the agent's first model uses a different provider", () => {
    const dir = createSandbox();
    writeFileSync(
      path.join(dir, "config.yml"),
      [
        "modelRoles:",
        "  fiel: anthropic/claude-opus-5-5:medium",
        "task:",
        "  agentAccountPools:",
        "    fiel-dragonling:",
        "      openai-codex:",
        "        - email:dead@example.com|org:org-dead",
      ].join("\n"),
    );
    writeFileSync(
      path.join(dir, "agents", "fiel-dragonling.md"),
      '---\nname: fiel-dragonling\nmodel: ["@fiel"]\n---\n',
    );
    initAuthDb(dir).close();

    expect(checkAgentAccountPool("fiel-dragonling", { agentDir: dir })).toEqual({ ok: true });
  });
});
