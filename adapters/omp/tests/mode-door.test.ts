import { expect, test } from "bun:test";

import { MODE_COMMANDS } from "../house-proof/mode-door.ts";
import { RECALL_POLICY_MODES } from "../house-proof/recall-policy.ts";

// Kills: a command missing a mode, or a mode no command reaches.
test("every mode command names a requested mode and every non-auto mode has a command", () => {
  expect(MODE_COMMANDS).toEqual({ magus: "work", paladin: "mixed", bard: "conversation", warlock: "conversation", rogue: "quiet", warrior: "auto" });
  for (const mode of RECALL_POLICY_MODES.filter((mode) => mode !== "auto")) expect(Object.values(MODE_COMMANDS)).toContain(mode);
});
