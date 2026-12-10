import { expect, spyOn, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import type { ExtensionContext } from "@oh-my-pi/pi-coding-agent/extensibility/extensions";
import { ompCompactionThreshold, readLegacyContextProposal } from "../house-proof/context.ts";

type BreakdownSource = Partial<Pick<ExtensionContext, "getContextBreakdown">>;

// OMP's ContextBreakdown (pi-coding-agent src/session/context-usage.ts:68-79), as
// ctx.getContextBreakdown resolves it (src/extensibility/extensions/types.ts:988).
const breakdown = (thresholdTokens: number | undefined) => ({
  model: undefined, contextWindow: 1_000_000, categories: [], usedTokens: 0,
  autoCompactBufferTokens: 0, freeTokens: 1_000_000, thresholdTokens,
});

test("the compaction threshold is OMP's own number; each failure warns once, and compaction off warns nothing", async () => {
  const warn = spyOn(console, "warn").mockImplementation(() => {});
  try {
    const off: BreakdownSource[] = [
      { getContextBreakdown: async () => breakdown(undefined) },
      { getContextBreakdown: async () => undefined },
    ];
    for (const silence of off) expect(await ompCompactionThreshold(silence)).toBeUndefined();
    expect(warn).toHaveBeenCalledTimes(0);

    const missing: BreakdownSource = {};
    const throwing: BreakdownSource = { getContextBreakdown: async () => { throw new Error("breakdown unavailable"); } };
    // The throw comes after the missing door: an earlier failure must not mute a different one.
    for (const failure of [missing, missing, throwing, throwing]) expect(await ompCompactionThreshold(failure)).toBeUndefined();
    expect(warn.mock.calls.map(([line]) => String(line))).toEqual([
      "[athanor] OMP exposes no getContextBreakdown; compaction threshold omitted",
      "[athanor] getContextBreakdown threw: breakdown unavailable; compaction threshold omitted",
    ]);

    const speaking: BreakdownSource = { getContextBreakdown: async () => breakdown(690_000) };
    expect(await ompCompactionThreshold(speaking)).toBe(690_000);
  } finally {
    warn.mockRestore();
  }
});

test("legacy adoption preserves valid bytes and never writes the source memo", () => {
  const root = mkdtempSync(path.join(tmpdir(), "athanor-context-adoption-"));
  const key = "room:session";
  const directory = path.join(root, ".omp", "runtime", "turn-additions");
  const file = path.join(directory, `${Bun.hash(key).toString(36)}.json`);
  mkdirSync(directory, { recursive: true });
  try {
    const source = JSON.stringify({ version: 1, turns: {
      visible: [{ customType: "solarisael-recall-context", content: "original\nbytes", timestamp: 1 }],
      hidden: [{ customType: "athanor-room-context", content: "old", timestamp: 2 }],
    } });
    writeFileSync(file, source);
    expect(readLegacyContextProposal(root, key, new Set(["visible"]))).toEqual({ status: "ready", memo: { version: 1, turns: [{
      turnId: "visible", blocks: [{ kind: "recall-context", content: "original\nbytes", timestamp: 1, details: null }],
    }] } });
    expect(readFileSync(file, "utf8")).toBe(source);
    const invalid = JSON.stringify({ version: 1, turns: {
      visible: [{ customType: "athanor-recall-context", content: String.fromCharCode(0xd800), timestamp: 1 }],
    } });
    writeFileSync(file, invalid);
    expect(readLegacyContextProposal(root, key, new Set(["visible"]))).toEqual({ status: "rejected", reason: "unpaired-surrogate" });
    expect(readFileSync(file, "utf8")).toBe(invalid);
  } finally {
    rmSync(root, { recursive: true });
  }
});
