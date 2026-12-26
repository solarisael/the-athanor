import type { ExtensionAPI, ExtensionContext } from "@oh-my-pi/pi-coding-agent/extensibility/extensions/types";
import type { HostClient } from "../core/src/client.ts";
import type { DoorConfig } from "../core/src/env.ts";
import { room as roomKey } from "../core/src/inputs.ts";
import type { OrihonMirror } from "../core/src/mirrors.ts";
import type { ServerResponse } from "../core/src/wire.ts";
import type { Pipeline } from "./pipeline.ts";

export const RECALL_MODES = ["auto", "conversation", "work", "mixed", "quiet"] as const;
export type RecallMode = (typeof RECALL_MODES)[number];

/** Classic RPG shortcuts mapped to the Host Recall policy modes. */
export const MODE_COMMANDS: Readonly<Record<string, RecallMode>> = {
  magus: "work",
  paladin: "mixed",
  bard: "conversation",
  warlock: "conversation",
  rogue: "quiet",
  warrior: "auto",
};

const recallChoices: readonly string[] = ["status", ...RECALL_MODES];

export type CommandSession = {
  readonly config: DoorConfig;
  readonly client: HostClient;
  readonly orihon: OrihonMirror;
  request(name: string, raw: unknown): Promise<ServerResponse>;
};

export type CommandHost = {
  readonly pipeline: Pipeline;
  current(): CommandSession | undefined;
  active(): CommandSession;
  rooms(): readonly string[];
  attach(room: string, ctx: ExtensionContext): Promise<CommandSession>;
  detach(ctx: ExtensionContext): void;
};

async function readRecall(session: CommandSession): Promise<RecallMode> {
  const reply = await session.request("recall_policy", {});
  if (reply.type !== "library" || reply.action !== "recall_policy_read") {
    throw new Error("Unexpected Recall policy reply");
  }
  return reply.policy.requested_mode;
}

async function setRecall(session: CommandSession, mode: RecallMode): Promise<RecallMode> {
  const reply = await session.request("set_recall_policy", { mode });
  if (reply.type !== "library" || reply.action !== "recall_policy_set") {
    throw new Error("Unexpected Recall policy reply");
  }
  return reply.policy.requested_mode;
}

export function registerCommands(pi: ExtensionAPI, host: CommandHost) {
  pi.registerCommand("recall", {
    description: "Show this room's Recall mode, or set it to auto, conversation, work, mixed or quiet",
    getArgumentCompletions: typed => recallChoices
      .filter(choice => choice.startsWith(typed))
      .map(choice => ({ value: choice, label: choice })),
    handler: async (args, ctx) => {
      const choice = args.trim() || "status";
      if (!recallChoices.includes(choice)) {
        ctx.ui.notify(`Usage: /recall ${recallChoices.join("|")}`, "warning");
        return;
      }
      try {
        const mode = await host.pipeline.run("Command", () => {
          const session = host.active();
          return choice === "status" ? readRecall(session) : setRecall(session, choice as RecallMode);
        });
        ctx.ui.notify(`Recall: ${mode}`, "info");
      } catch (error) {
        ctx.ui.notify(`Athanor: ${error instanceof Error ? error.message : "Recall unavailable"}`, "error");
      }
    },
  });

  for (const [word, mode] of Object.entries(MODE_COMMANDS)) {
    pi.registerCommand(word, {
      description: `Set this room's Recall mode to ${mode}`,
      handler: async (_args, ctx) => {
        try {
          const applied = await host.pipeline.run("Command", () => setRecall(host.active(), mode));
          ctx.ui.notify(`${word}: Recall mode ${applied}`, "info");
        } catch (error) {
          ctx.ui.notify(`Athanor: ${error instanceof Error ? error.message : `${word} unavailable`}`, "error");
        }
      },
    });
  }

  pi.registerCommand("insula", {
    description: "Show Host health and Insula transition count for this room",
    handler: async (_args, ctx) => {
      try {
        const summary = await host.pipeline.run("Command", async () => {
          const session = host.active();
          const health = await session.client.health();
          const insula = await session.client.insulaStatus();
          return `Insula (${session.config.room}): ${insula.transitions} transitions · Host ${health.mode} (${health.rooms} rooms)`;
        });
        ctx.ui.notify(summary, "info");
      } catch (error) {
        ctx.ui.notify(`Athanor: ${error instanceof Error ? error.message : "Insula unavailable"}`, "error");
      }
    },
  });

  pi.registerCommand("spirit", {
    description: "Show attached room (/spirit), attach to a room (/spirit <room>), or detach (/spirit off)",
    getArgumentCompletions: typed => {
      const choices = ["status", "off"];
      for (const name of host.rooms()) if (!choices.includes(name)) choices.push(name);
      return choices
        .filter(choice => choice.startsWith(typed))
        .map(choice => ({ value: choice, label: choice }));
    },
    handler: async (args, ctx) => {
      const target = args.trim();
      if (!target || target === "status") {
        const session = host.current();
        if (!session) {
          ctx.ui.notify("Spirit: detached (use /spirit <room> to attach)", "info");
          return;
        }
        try {
          const summary = await host.pipeline.run("Command", async () => {
            const active = host.active();
            const health = await active.client.health();
            const recall = await readRecall(active);
            const orihon = await active.request("orihon_status", {});
            const orihonMode = orihon.type === "research" && orihon.action === "orihon_status"
              ? orihon.mode : active.orihon.mode ?? "unknown";
            return `Spirit: ${active.config.room} (operator: ${active.config.operator} · recall: ${recall} · orihon: ${orihonMode} · host: ${health.mode})`;
          });
          ctx.ui.notify(summary, "info");
        } catch (error) {
          ctx.ui.notify(`Athanor: ${error instanceof Error ? error.message : "Spirit status unavailable"}`, "error");
        }
        return;
      }

      if (target === "off") {
        if (ctx.agent.kind === "sub") {
          ctx.ui.notify("Athanor: subagents cannot detach the room", "warning");
          return;
        }
        try {
          await host.pipeline.run("Command", () => host.detach(ctx));
          ctx.ui.notify("Spirit: detached", "info");
        } catch (error) {
          ctx.ui.notify(`Athanor: ${error instanceof Error ? error.message : "Detach failed"}`, "error");
        }
        return;
      }

      if (ctx.agent.kind === "sub") {
        ctx.ui.notify("Athanor: subagents cannot switch rooms", "warning");
        return;
      }

      const parsed = roomKey.safeParse(target);
      if (!parsed.success) {
        ctx.ui.notify("Usage: /spirit [status|off|<room>]", "warning");
        return;
      }

      try {
        const attached = await host.pipeline.run("Command", () => host.attach(parsed.data, ctx));
        ctx.ui.notify(`Spirit: attached to ${attached.config.room}`, "info");
      } catch (error) {
        ctx.ui.notify(`Athanor: ${error instanceof Error ? error.message : "Attach failed"}`, "error");
      }
    },
  });
}
