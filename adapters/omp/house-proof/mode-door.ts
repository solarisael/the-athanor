/**
 * Mode slash commands (`/magus`, `/paladin`, `/bard`, `/warlock`, `/rogue`,
 * `/warrior`). A command is an explicit session mode decision sent to the Host
 * via `recall_policy`; the Host owns resolved mode and context rendering.
 */

import type { RequestedRecallMode } from "./recall-policy.ts";

export const MODE_COMMANDS: Readonly<Record<string, RequestedRecallMode>> = {
  magus: "work",
  paladin: "mixed",
  bard: "conversation",
  warlock: "conversation",
  rogue: "quiet",
  warrior: "auto",
};

