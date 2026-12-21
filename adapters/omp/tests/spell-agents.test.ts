import { describe, expect, test } from "bun:test";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { generateSpellAgents, renderSpellAgentMarkdown } from "../house-proof/spell-agents.ts";

const REPO_ROOT = path.resolve(import.meta.dir, "../../..");
const LOCUST_DIR = path.join(REPO_ROOT, "spells/locust-swarm");

describe("OMP spell tier-chain agent generator (#44 Layer 1)", () => {
  test("generates read-only OMP agent files for locust-swarm from resolved tier chains", () => {
    const outDir = mkdtempSync(path.join(tmpdir(), "athanor-spell-agents-"));
    try {
      const agents = generateSpellAgents({
        spellDir: LOCUST_DIR,
        outDir,
        tierChains: {
          "swarm-cheap": {
            tier: "swarm-cheap",
            scope: "house",
            chain: ["test-provider/cheap-a", "test-provider/cheap-b"],
            strictModels: true,
          },
          "verifier-sharp": {
            tier: "verifier-sharp",
            scope: "tuner",
            chain: ["test-provider/sharp-a"],
            strictModels: true,
          },
        },
      });

      expect(agents.map((a) => a.agentName)).toEqual([
        "locust-swarm-scout",
        "locust-swarm-verifier",
      ]);

      const scoutMd = readFileSync(path.join(outDir, "locust-swarm-scout.md"), "utf8");
      expect(scoutMd).toContain("name: locust-swarm-scout");
      expect(scoutMd).toContain("tools: [read, grep, glob]");
      expect(scoutMd).toContain('model: ["test-provider/cheap-a", "test-provider/cheap-b"]');
      expect(scoutMd).toContain("# Locust Swarm — Scout Role");

      const verifierMd = readFileSync(path.join(outDir, "locust-swarm-verifier.md"), "utf8");
      expect(verifierMd).toContain("name: locust-swarm-verifier");
      expect(verifierMd).toContain('model: ["test-provider/sharp-a"]');
      expect(verifierMd).toContain("scope=tuner");
    } finally {
      rmSync(outDir, { recursive: true, force: true });
    }
  });

  test("refuses missing tier binding loudly", () => {
    expect(() =>
      generateSpellAgents({
        spellDir: LOCUST_DIR,
        tierChains: {
          "swarm-cheap": {
            tier: "swarm-cheap",
            scope: "house",
            chain: ["test-provider/cheap-a"],
            strictModels: true,
          },
        },
      }),
    ).toThrow(/verifier-sharp/);
  });

  test("refuses write/exec tools on map-reduce roles and hardcoded provider tiers", () => {
    expect(() =>
      renderSpellAgentMarkdown({
        spell: {
          id: "bad-spell",
          version: "1",
          class: "map-reduce",
          purpose: "Test refusal",
          roles: {},
        },
        roleName: "scout",
        role: { tier: "swarm-cheap", tools: ["read", "bash"], promptFile: "prompts/scout.md" },
        tierChain: {
          tier: "swarm-cheap",
          scope: "house",
          chain: ["test-provider/cheap-a"],
          strictModels: true,
        },
        promptBody: "# Test",
      }),
    ).toThrow(/read-only/);

    expect(() =>
      renderSpellAgentMarkdown({
        spell: {
          id: "bad-spell",
          version: "1",
          class: "map-reduce",
          purpose: "Test refusal",
          roles: {},
        },
        roleName: "scout",
        role: { tier: "test-provider/model-x", tools: ["read"], promptFile: "prompts/scout.md" },
        tierChain: {
          tier: "test-provider/model-x",
          scope: "house",
          chain: ["test-provider/model-x"],
          strictModels: true,
        },
        promptBody: "# Test",
      }),
    ).toThrow(/portable kebab-case tier slug/);
  });
});
