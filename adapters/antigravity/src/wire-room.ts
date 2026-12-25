#!/usr/bin/env bun
import { existsSync, lstatSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { z } from "zod/v4";
import { resolveEnv } from "../../core/src/env.ts";

const object = z.record(z.string(), z.unknown());
const script = "adapters/antigravity/src/hook.ts";
const events = ["SessionStart", "PreInvocation", "Stop"];

function config(path: string) {
  if (!existsSync(path)) return {};
  if (!lstatSync(path).isFile()) throw new Error("Expected a regular config file");

  return object.parse(JSON.parse(readFileSync(path, "utf8")));
}

function save(path: string, value: Record<string, unknown>) {
  const temp = `${path}.${crypto.randomUUID()}`;
  try {
    writeFileSync(temp, JSON.stringify(value, null, 2) + "\n", { flag: "wx", mode: 0o600 });
    renameSync(temp, path);
  } finally {
    rmSync(temp, { force: true });
  }
}

function quote(path: string) {
  if (process.platform !== "win32") return `'${path.replaceAll("'", "'\\''")}'`;
  if (/["%!\r\n]/.test(path)) throw new Error("Unsafe cmd path");

  return `"${path}"`;
}

function isHouseHandler(value: unknown) {
  return typeof value === "object" && value !== null && "command" in value &&
    typeof value.command === "string" && value.command.replaceAll("\\", "/").includes(script);
}

export function wireRoom(directory: string, root = resolve(import.meta.dir, "../../..")) {
  const marker = config(join(directory, ".athanor-room.json"));
  const { room } = resolveEnv();
  const server = resolve(root, "adapters/house-mcp/src/server.ts");
  const hook = resolve(root, script);

  if (marker.room !== room) throw new Error("Provisioned room does not match ATHANOR_ROOM");
  if (!lstatSync(server).isFile() || !lstatSync(hook).isFile()) throw new Error("Missing House doors");

  const agents = resolve(directory, ".agents");
  mkdirSync(agents, { recursive: true });

  if (!lstatSync(agents).isDirectory()) throw new Error("Expected a local .agents directory");

  const mcpConfig = join(agents, "mcp_config.json");
  const hooks = join(agents, "hooks.json");
  const mcp = config(mcpConfig);
  const groups = config(hooks);
  const servers = object.default({}).parse(mcp.mcpServers);
  const command = `bun ${quote(hook)} ${room}`;

  // Only the validated room is pinned on disk. Credentials come from the launcher.
  servers["athanor-house"] = { command: "bun", args: [server], env: { ATHANOR_ROOM: room } };
  groups.athanor ??= {};

  for (const [name, value] of Object.entries(groups)) {
    const group = object.safeParse(value);

    if (!group.success && name !== "athanor") continue;
    if (!group.success) throw group.error;

    for (const event of events) {
      if (group.data[event] === undefined && name !== "athanor") continue;

      const handlers = z.array(z.unknown()).default([]).parse(group.data[event]).filter(item => !isHouseHandler(item));

      if (name === "athanor") handlers.push({ type: "command", command, timeout: 25 });

      group.data[event] = handlers;
    }

    groups[name] = group.data;
  }

  save(mcpConfig, { ...mcp, mcpServers: servers });
  save(hooks, groups);

  return { mcpConfig, hooks };
}

if (import.meta.main) {
  try {
    const { positionals, values } = parseArgs({
      args: process.argv.slice(2), allowPositionals: true, options: { "repo-root": { type: "string" } },
    });

    if (positionals.length !== 1) throw new Error("Expected one provisioned room directory");

    wireRoom(positionals[0], values["repo-root"]);
  } catch {
    console.error("Room wiring refused. Check the House environment, room marker and .agents configs.");
    process.exitCode = 1;
  }
}
