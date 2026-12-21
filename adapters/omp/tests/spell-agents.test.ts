import { describe, expect, test } from "bun:test";
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { parseAgent } from "@oh-my-pi/pi-coding-agent/task/agents";
import { generateSpellAgents, renderSpellAgentMarkdown } from "../house-proof/spell-agents.ts";

const REPO_ROOT = path.resolve(import.meta.dir, "../../..");
const LOCUST_DIR = path.join(REPO_ROOT, "spells/locust-swarm");

describe("OMP spell tier-chain agent generator (#44 Layer 1)", () => {
  test("generates read-only OMP agent files that round-trip cleanly through OMP's real parseAgent loader", () => {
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

      const scoutPath = path.join(outDir, "locust-swarm-scout.md");
      const scoutMd = readFileSync(scoutPath, "utf8");
      const parsedScout = parseAgent(scoutPath, scoutMd, "project", "fatal");
      expect(parsedScout.name).toBe("locust-swarm-scout");
      expect(parsedScout.tools).toEqual(["read", "grep", "glob"]);
      expect(parsedScout.model).toEqual(["test-provider/cheap-a", "test-provider/cheap-b"]);
      expect(parsedScout.systemPrompt).toContain("# Locust Swarm — Scout Role");

      const verifierPath = path.join(outDir, "locust-swarm-verifier.md");
      const verifierMd = readFileSync(verifierPath, "utf8");
      const parsedVerifier = parseAgent(verifierPath, verifierMd, "project", "fatal");
      expect(parsedVerifier.name).toBe("locust-swarm-verifier");
      expect(parsedVerifier.tools).toEqual(["read", "grep", "glob"]);
      expect(parsedVerifier.model).toEqual(["test-provider/sharp-a"]);
      expect(parsedVerifier.description).toContain("scope tuner");
      expect(parsedVerifier.systemPrompt).toContain("# Locust Swarm — Verifier Role");
    } finally {
      rmSync(outDir, { recursive: true, force: true });
    }
  });

  test("structured YAML encoding preserves YAML-special characters across OMP parseAgent round-trip", () => {
    const generated = renderSpellAgentMarkdown({
      spell: {
        id: "locust-swarm",
        version: "1",
        class: "map-reduce",
        purpose: "Test YAML round-trip",
        roles: {},
      },
      roleName: "scout",
      role: {
        tier: "swarm-cheap",
        tools: ["read", "grep"],
        promptFile: "prompts/scout.md",
        description: 'Check: [a, b] # "quoted" & literal',
      },
      tierChain: {
        tier: "swarm-cheap",
        scope: "house",
        chain: ["test-provider/model-1"],
        strictModels: true,
      },
      promptBody: "# Scout body\n\nInspect one target.",
    });

    const parsed = parseAgent("locust-swarm-scout.md", generated.content, "project", "fatal");
    expect(parsed.name).toBe("locust-swarm-scout");
    expect(parsed.description).toBe('Check: [a, b] # "quoted" & literal');
    expect(parsed.tools).toEqual(["read", "grep"]);
    expect(parsed.model).toEqual(["test-provider/model-1"]);
  });

  test("refuses symlink promptFile escaping canonical spellDir", () => {
    const tmp = mkdtempSync(path.join(tmpdir(), "athanor-spell-symlink-"));
    try {
      const outside = path.join(tmp, "secret.md");
      writeFileSync(outside, "# Outside secret prompt\n", "utf8");
      const spellDir = path.join(tmp, "spell");
      mkdirSync(path.join(spellDir, "prompts"), { recursive: true });
      symlinkSync(outside, path.join(spellDir, "prompts", "scout.md"));
      writeFileSync(
        path.join(spellDir, "spell.json"),
        JSON.stringify({
          id: "symlink-spell",
          version: "1",
          class: "map-reduce",
          purpose: "Symlink escape test",
          roles: {
            scout: {
              tier: "swarm-cheap",
              tools: ["read"],
              promptFile: "prompts/scout.md",
            },
          },
        }),
        "utf8",
      );

      expect(() =>
        generateSpellAgents({
          spellDir,
          tierChains: {
            "swarm-cheap": {
              tier: "swarm-cheap",
              scope: "house",
              chain: ["test-provider/cheap-a"],
              strictModels: true,
            },
          },
        }),
      ).toThrow(/escapes canonical spellDir/);
    } finally {
      rmSync(tmp, { recursive: true, force: true });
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

  test("enforces read-only tool allowlist on map-reduce roles and rejects hardcoded provider tiers", () => {
    for (const badTool of ["bash", "write", "web_fetch", "mcp_call", "custom_exec"]) {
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
          role: { tier: "swarm-cheap", tools: ["read", badTool], promptFile: "prompts/scout.md" },
          tierChain: {
            tier: "swarm-cheap",
            scope: "house",
            chain: ["test-provider/cheap-a"],
            strictModels: true,
          },
          promptBody: "# Test",
        }),
      ).toThrow(/known read-only tools/);
    }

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
