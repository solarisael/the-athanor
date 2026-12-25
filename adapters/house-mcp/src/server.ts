#!/usr/bin/env bun
import { McpServer } from "@modelcontextprotocol/sdk/server/mcp.js";
import { StdioServerTransport } from "@modelcontextprotocol/sdk/server/stdio.js";
import type { CallToolResult } from "@modelcontextprotocol/sdk/types.js";
import { version } from "../../../package.json";
import { catalog } from "../../core/src/catalog.ts";
import { HostClient } from "../../core/src/client.ts";
import { resolveEnv } from "../../core/src/env.ts";

async function serve() {
  const config = resolveEnv();
  const server = new McpServer({ name: "athanor-house", version });

  for (const tool of catalog) {
    if (tool.surfaces.mcp !== true) continue;

    server.registerTool(tool.name, {
      description: tool.description,
      inputSchema: tool.schema,
    }, async (parsed: unknown): Promise<CallToolResult> => {
      // The SDK has already validated the arguments with the catalog schema.
      const host = new HostClient(config);

      try {
        const response = await host.request(tool.command(parsed));
        const text = JSON.stringify(response, (_, value: unknown) =>
          typeof value === "string" ? value.replaceAll(config.token, "[REDACTED]") : value,
        );

        return { content: [{ type: "text", text }] };
      } catch (error) {
        const message = error instanceof Error ? error.message : "House request failed";
        const text = message.replaceAll(config.token, "[REDACTED]");

        return { isError: true, content: [{ type: "text", text }] };
      } finally {
        host.close();
      }
    });
  }

  await server.connect(new StdioServerTransport());
}

if (import.meta.main) {
  try {
    await serve();
  } catch {
    console.error("House MCP startup refused. Check ATHANOR_URL, ATHANOR_TOKEN, ATHANOR_ROOM and ATHANOR_OPERATOR.");
    process.exitCode = 1;
  }
}
