/**
 * The House organs over MCP stdio, for any MCP harness.
 *
 * Invariants:
 * - Stdout carries JSON-RPC frames only. Logs go to stderr.
 * - One tool table. Every tool comes from `registerSolarisaelTools` in
 *   adapters/omp/house-proof/tools.ts, captured through a small `pi`. Nothing
 *   here declares a schema; only the OMP-only tools below are left out.
 * - One room per process: ATHANOR_CLIENT_ROOM_DIR, or the launch directory,
 *   resolved by adapters/omp/house-proof/room.ts. No room, no server.
 * - One session per process: `mcp-<uuid>`, the room's top-level session here,
 *   as an OMP spirit session is in its own process.
 * - Host access is the OMP session's: the House-wide token. resolveHostEnvironment
 *   (adapters/core) takes each Host key from the environment, else from
 *   client.json (Windows), else from the Linux data root, so the server needs
 *   no OMP environment.
 */
import { randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import { McpServer } from "@modelcontextprotocol/sdk/server/mcp.js";
import { StdioServerTransport } from "@modelcontextprotocol/sdk/server/stdio.js";
import type { CallToolResult } from "@modelcontextprotocol/sdk/types.js";
import { z } from "zod";
import {
  errorText,
  openHouseSession as openCoreHouseSession,
  StartupRefusal,
  toolContext,
  type HouseSession,
  type ToolContext,
} from "../../core/src/index.ts";
import { registerSolarisaelTools } from "../../omp/house-proof/tools.ts";

export {
  readOrgans,
  resolveHostEnvironment,
  resolveRoom,
  StartupRefusal,
  toolContext,
  type HouseSession,
  type ToolContext,
} from "../../core/src/index.ts";

const SERVER_NAME = "athanor-house";

// Tools that need OMP state an MCP host does not have. Every other tool that
// registerSolarisaelTools registers is exposed. Paths are under adapters/omp.
export const OMP_ONLY_TOOLS: Readonly<Record<string, string>> = Object.freeze({
  // childLogPage and the image branch read OMP transcript files through
  // ctx.sessionManager.getSessionFile() (house-proof/tools.ts); the `id+n`
  // lines zoom/date/unfold open belong to OMP's live <chat> view.
  zoom: "reads OMP transcript files through ctx.sessionManager",
  date: "reads timestamps for OMP's live <chat> view ids",
  unfold: "expands OMP's live <chat> view entries",
  // Resolves the selector with ctx.models.resolve and applies it with
  // pi.setModel (house-proof/tools.ts).
  house_model_default: "needs the OMP model registry and pi.setModel",
  // Worker dispatch packets target OMP's task tool and worker enrollment hooks.
  house_dispatch: "builds OMP task-tool packets and relies on OMP worker enrollment",
  familiar_dispatch: "builds OMP familiar task-tool packets",
  house_routing_mode: "controls OMP per-turn worker-routing injection",
  // kittenLineageDiagnostics() counts this OMP process's task events
  // (kitten-lineage.ts).
  kitten_lineage_status: "reports in-process OMP diagnostics",
  // homeResource, homeSessionStatus, issueSessionCommand and
  // sessionCommandStatus all start with requireAttached (house-proof/session.ts).
  // Only an OMP `/spirit` attach mints that attachment: attachConversation
  // sends harness "omp" and requires a session file.
  home_resources: "needs an OMP home attachment",
  home_resource_write: "needs an OMP home attachment",
  house_sessions: "needs an OMP home attachment",
  session_control: "issues agent and session controls from an OMP attachment",
  // registerRestartDoor restarts this exact OMP instance through its
  // attachment and launcher (house-proof/restart-door.ts).
  request_restart: "restarts the OMP process",
});

type ToolContent = CallToolResult["content"];

type HouseToolResult = { content: ToolContent; isError?: boolean; details?: unknown };

export type HouseTool = {
  name: string;
  label?: string;
  description?: string;
  parameters: z.ZodObject;
  approval?: string;
  execute(
    toolCallId: string,
    params: Record<string, unknown>,
    signal: AbortSignal | undefined,
    onUpdate: undefined,
    ctx: ToolContext,
  ): Promise<HouseToolResult>;
};

export function log(message: string): void {
  process.stderr.write(`[${SERVER_NAME}] ${message}\n`);
}

/** Resolves the Host keys and the room, and mints this process's `mcp-<uuid>` session. */
export function openHouseSession(cwd: string = process.cwd()): HouseSession {
  return openCoreHouseSession(cwd, { log });
}

/** Every tool registerSolarisaelTools registers, OMP-only ones included. */
export function captureHouseTools(version: string): HouseTool[] {
  const tools: HouseTool[] = [];
  const pi = {
    zod: z,
    registerTool(definition: HouseTool) {
      tools.push(definition);
    },
    on() {},
    registerCommand() {},
    registerHook() {},
  };
  registerSolarisaelTools(pi, { version });
  return tools;
}

export function createHouseMcpServer(house: HouseSession, version: string): McpServer {
  const server = new McpServer(
    { name: SERVER_NAME, version },
    { capabilities: { tools: {} }, instructions: house.instructions },
  );
  const ctx = toolContext(house.room.effectiveRoomDir, house.session);

  for (const tool of captureHouseTools(version)) {
    if (Object.hasOwn(OMP_ONLY_TOOLS, tool.name)) continue;
    const shape = tool.parameters?.shape;
    if (!shape) throw new Error(`${tool.name}: the schema has no object shape, so it cannot be exposed`);
    server.registerTool(
      tool.name,
      {
        title: tool.label,
        description: tool.description,
        // Loose, so an unknown key reaches registerHouseTool's refusal by name
        // instead of being stripped by the SDK's parse.
        inputSchema: z.looseObject(shape),
        ...(tool.approval ? { annotations: { readOnlyHint: tool.approval === "read" } } : {}),
      },
      async (params, extra) => {
        const result = await tool.execute(randomUUID(), params, extra.signal, undefined, ctx);
        return { content: result.content, ...(result.isError ? { isError: true } : {}) };
      },
    );
  }
  return server;
}

export function adapterVersion(): string {
  const { version } = JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8"));
  if (typeof version !== "string" || !version) throw new Error("The adapter package has no version.");
  return version;
}

/** Resolves after the connection closes. */
export async function startStdioServer(): Promise<void> {
  const version = adapterVersion();
  const house = openHouseSession();
  const server = createHouseMcpServer(house, version);
  const done = Promise.withResolvers<void>();
  let stopping: Promise<void> | undefined;
  const stop = (): Promise<void> => {
    stopping ??= server.close();
    return stopping;
  };
  const requestStop = () => { void stop().then(done.resolve, done.reject); };
  server.server.onerror = (error) => log(`transport error: ${error.message}`);
  server.server.onclose = requestStop;
  process.once("SIGINT", requestStop);
  process.once("SIGTERM", requestStop);
  // The SDK does not observe stdin EOF.
  process.stdin.once("end", requestStop);
  try {
    await server.connect(new StdioServerTransport());
    log(`ready on stdio: room ${house.room.room} as ${house.room.spirit}, session ${house.session}`);
    await done.promise;
  } finally {
    process.removeListener("SIGINT", requestStop);
    process.removeListener("SIGTERM", requestStop);
    process.stdin.removeListener("end", requestStop);
    await stop();
  }
}

if (import.meta.main) {
  try {
    await startStdioServer();
  } catch (error) {
    log(error instanceof StartupRefusal ? `refused: ${error.message}` : `failed: ${errorText(error)}`);
    process.exitCode = 1;
  }
}
