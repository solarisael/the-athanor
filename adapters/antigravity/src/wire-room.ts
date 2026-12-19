// Wires a provisioned room for Antigravity: the House MCP server in
// <room>/.agents/mcp_config.json and the lifecycle hooks in
// <room>/.agents/hooks.json. A second run changes nothing, and every entry
// that is not Athanor's stays as it was.
//
//   bun src/wire-room.ts <roomDir> [--repo-root <path>]
import { existsSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { errorText, readJsonState, writeJsonStateAtomic } from "../../core/src/index.ts";
import { AUTOMATIC_CONTEXT_IO_TIMEOUT_MS, CAPTURE_TIMEOUT_MS } from "../../omp/house-proof/constants.ts";
import { isValidRoomKey } from "../../omp/house-proof/room.ts";

const SERVER_NAME = "athanor-house";
const HOOK_NAME = "athanor";
// Any handler whose command runs this script is Athanor's, whatever the
// checkout path or the named hook it sits in.
const HOOK_SCRIPT = "adapters/antigravity/src/hook.ts";
// Seconds for Bun to start and the room to resolve, on top of the Host wait.
const HOOK_STARTUP_SECONDS = 5;
const HOOK_TIMEOUTS = {
  SessionStart: Math.ceil(AUTOMATIC_CONTEXT_IO_TIMEOUT_MS / 1000) + HOOK_STARTUP_SECONDS,
  PreInvocation: Math.ceil(AUTOMATIC_CONTEXT_IO_TIMEOUT_MS / 1000) + HOOK_STARTUP_SECONDS,
  Stop: Math.ceil(CAPTURE_TIMEOUT_MS / 1000) + HOOK_STARTUP_SECONDS,
} as const;
const DEFAULT_REPO_ROOT = fileURLToPath(new URL("../../..", import.meta.url));

type JsonObject = Record<string, unknown>;

export type RoomWiring = { mcpConfig: string; hooks: string };

function isObject(value: unknown): value is JsonObject {
  return Boolean(value) && typeof value === "object" && !Array.isArray(value);
}

// Antigravity runs a hook command with `sh -c`, or with `cmd /c` on Windows.
function shellQuote(value: string): string {
  return process.platform === "win32" ? `"${value}"` : `'${value.replaceAll("'", `'\\''`)}'`;
}

function isAthanorHandler(entry: unknown): boolean {
  return isObject(entry) && typeof entry.command === "string" && entry.command.replaceAll("\\", "/").includes(HOOK_SCRIPT);
}

function withServer(config: JsonObject, server: JsonObject): JsonObject {
  const servers = config.mcpServers ?? {};

  if (!isObject(servers)) throw new Error("mcp_config.json holds an mcpServers that is not an object");

  return { ...config, mcpServers: { ...servers, [SERVER_NAME]: server } };
}

// Drops Athanor's handlers from every named hook, then gives the `athanor`
// named hook exactly one handler per event. Its other keys, such as a user's
// `"enabled": false`, stay.
function withHooks(config: JsonObject, command: string): JsonObject {
  const wired: JsonObject = {};

  for (const [name, hook] of Object.entries(config)) {
    if (!isObject(hook)) {
      wired[name] = hook;
      continue;
    }

    const kept: JsonObject = { ...hook };

    for (const event of Object.keys(HOOK_TIMEOUTS)) {
      const handlers = kept[event];

      if (Array.isArray(handlers)) kept[event] = handlers.filter((entry) => !isAthanorHandler(entry));
    }

    wired[name] = kept;
  }

  const athanor: JsonObject = isObject(wired[HOOK_NAME]) ? wired[HOOK_NAME] : {};

  for (const [event, timeout] of Object.entries(HOOK_TIMEOUTS)) {
    const handlers = Array.isArray(athanor[event]) ? athanor[event] : [];

    athanor[event] = [...handlers, { type: "command", command, timeout }];
  }

  wired[HOOK_NAME] = athanor;

  return wired;
}

export function wireRoom(roomDir: string, repoRoot: string = DEFAULT_REPO_ROOT): RoomWiring {
  const room = path.resolve(roomDir);
  const repo = path.resolve(repoRoot);
  const server = path.join(repo, "adapters", "house-mcp", "src", "server.ts");
  const hook = path.join(repo, "adapters", "antigravity", "src", "hook.ts");
  const marker = readJsonState<{ room?: unknown }>(path.join(room, ".athanor-room.json"));

  if (!isValidRoomKey(marker?.room)) {
    throw new Error(`${room} is not a provisioned room: no .athanor-room.json in it names a valid room`);
  }
  if (!existsSync(server) || !existsSync(hook)) {
    throw new Error(`${repo} is not a checkout of The Athanor: ${server} or ${hook} is missing`);
  }

  const mcpConfig = path.join(room, ".agents", "mcp_config.json");
  const hooks = path.join(room, ".agents", "hooks.json");
  // Both files parse before either is written, so a broken one wires nothing.
  const mcpWired = withServer(readJsonState<JsonObject>(mcpConfig) ?? {}, {
    command: "bun",
    args: [server],
    env: { ATHANOR_CLIENT_ROOM_DIR: room },
  });
  const hooksWired = withHooks(readJsonState<JsonObject>(hooks) ?? {}, `bun ${shellQuote(hook)}`);

  writeJsonStateAtomic(mcpConfig, mcpWired);
  writeJsonStateAtomic(hooks, hooksWired);

  return { mcpConfig, hooks };
}

if (import.meta.main) {
  try {
    const { values, positionals } = parseArgs({
      args: process.argv.slice(2),
      options: { "repo-root": { type: "string" } },
      allowPositionals: true,
    });

    if (positionals.length !== 1) throw new Error("usage: bun src/wire-room.ts <roomDir> [--repo-root <path>]");

    const wired = wireRoom(positionals[0], values["repo-root"]);

    console.log(`wired ${wired.mcpConfig} and ${wired.hooks}`);
  } catch (error) {
    console.error(`refused: ${errorText(error)}`);
    process.exitCode = 1;
  }
}
