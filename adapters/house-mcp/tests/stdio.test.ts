import { expect, test } from "bun:test";
import { resolve } from "node:path";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport } from "@modelcontextprotocol/sdk/client/stdio.js";
import { CallToolResultSchema } from "@modelcontextprotocol/sdk/types.js";
import { version } from "../../../package.json";
import { catalog } from "../../core/src/catalog.ts";
import { serverResponse } from "../../core/src/wire.ts";

const server = resolve(import.meta.dir, "../src/server.ts");

test("unconfigured stdio refuses before emitting a frame and keeps secrets out of stderr", async () => {
  const secret = crypto.randomUUID();
  const child = Bun.spawn([process.execPath, "--no-env-file", server], {
    env: { ATHANOR_TOKEN: secret }, stdin: "ignore", stdout: "pipe", stderr: "pipe", timeout: 3000,
  });
  const [code, out, err] = await Promise.all([
    child.exited, new Response(child.stdout).text(), new Response(child.stderr).text(),
  ]);

  expect(code).toBe(1);
  expect((out + err).includes(secret)).toBe(false);
  expect(out).toBe("");
  expect(err).toContain("startup refused");
});

test("the SDK lists the MCP catalog, rejects extra fields and reads live House records", async () => {
  const { SANDBOX_URL: url, SANDBOX_TOKEN: token, SANDBOX_MODE: mode } = process.env;

  if (!url || !/^http:\/\/127\.0\.0\.1:\d+$/.test(url) || !token || (mode !== "postgres" && mode !== "vault")) {
    throw new Error("Run through verify_doors.sh inside a House sandbox");
  }

  const transport = new StdioClientTransport({
    command: process.execPath, args: ["--no-env-file", server], stderr: "pipe",
    env: { ATHANOR_URL: url, ATHANOR_TOKEN: token, ATHANOR_ROOM: "study", ATHANOR_OPERATOR: "reader" },
  });
  const client = new Client({ name: "house-stdio-check", version });
  let errors = "";
  transport.stderr?.on("data", chunk => { errors += String(chunk); });
  client.onerror = error => { errors += error.message; };

  const call = async (name: string, args: Record<string, unknown>) => {
    const result = CallToolResultSchema.parse(await client.callTool({ name, arguments: args }));

    expect(JSON.stringify(result).includes(token)).toBe(false);

    return result;
  };

  try {
    await client.connect(transport);
    const listed = await client.listTools();
    const expected = catalog.filter(tool => tool.surfaces.mcp);

    expect(JSON.stringify(listed).includes(token)).toBe(false);
    expect(listed.tools.map(tool => tool.name).sort()).toEqual(expected.map(tool => tool.name).sort());
    expect(listed.tools.find(tool => tool.name === "recall")?.inputSchema.required).toContain("query");
    // Some harnesses cannot follow references inside a tool schema.
    expect(JSON.stringify(listed)).not.toContain('"$ref"');
    expect((await call("recall", { query: "lighthouse", room: "garden" })).isError).toBe(true);

    const query = "tinpetrel";
    const note = await call("remember", {
      kind: "memory", scope: { scope: "private" }, title: "MCP tide table", body: "A tinpetrel flew inland.",
    });

    expect(Boolean(note.isError)).toBe(false);

    const result = await call("recall", { query });
    const block = result.content[0];

    if (result.isError || block?.type !== "text") throw new Error("MCP recall failed");

    const response = serverResponse.parse(JSON.parse(block.text));

    if (response.type !== "recall") throw new Error("Expected recall results");

    expect(response.hits.some(hit => hit.excerpt.includes("A tinpetrel flew inland."))).toBe(true);

    if (mode === "postgres") {
      const request = async (name: string, args: Record<string, unknown>) => {
        const result = await call(name, args);
        const content = result.content[0];
        if (result.isError || content?.type !== "text") throw new Error(`MCP ${name} failed`);
        return serverResponse.parse(JSON.parse(content.text));
      };
      const lesson = {
        kind: "lesson", family: "coding", slug: "mcp-lantern", tags: ["mcp-beacon"], title: "Light", body: "Light the lantern.",
      };
      const first = await request("remember", lesson);
      if (first.type !== "remember_write") throw new Error("Missing lesson receipt");
      const rule = "Check the wick.";
      const next = await request("remember", { ...lesson, rule, supersedes: Number(first.id) });
      if (next.type !== "remember_write") throw new Error("Missing replacement receipt");

      const id = Number(next.id);
      const search = { family: lesson.family, tag: lesson.tags[0] };
      expect(await request("lessons", search)).toMatchObject({ lessons: [{ id, rule, authority_state: "active" }] });
      const exact = { family: lesson.family, ids: [Number(first.id), id] };
      expect(await request("lessons", exact)).toMatchObject({
        lessons: [{ id, rule, redirected_from: [Number(first.id)] }],
      });
      const target = { family: lesson.family, id, expected_title: lesson.title };
      const stale = { ...target, expected_title: "Old title" };
      expect((await call("update_lesson", { target: stale, patch: { archive: true } })).isError).toBe(true);
      expect(await request("update_lesson", { target, patch: { archive: true } })).toMatchObject({
        lesson: { id, rule, authority_state: "archived", superseded_by: null },
      });
      expect(await request("lessons", search)).toMatchObject({ lessons: [] });
      const history = [
        { id: Number(first.id), authority_state: "superseded", superseded_by: id },
        { id, authority_state: "archived", superseded_by: null },
      ];
      expect(await request("lessons", { ...search, include_inactive: true })).toMatchObject({ lessons: history });
      expect(await request("lessons", exact)).toMatchObject({ lessons: [] });
    }

    const state = await call("room_state", {});
    expect(state.content).toEqual([{ type: "text", text: expect.stringContaining('"lifecycle":"active"') }]);

    const status = await call("familiar_status", {});
    expect(Boolean(status.isError)).toBe(mode === "vault");
    expect(status.content).toEqual([{ type: "text", text: expect.stringContaining(
      mode === "vault" ? "postgres_required" : '"effective"',
    ) }]);

    const body = "The MCP lamp is trimmed.";
    const slept = await call("sleep", { body });
    const woke = await call("wake", {});

    for (const reply of [slept, woke]) expect(Boolean(reply.isError)).toBe(mode === "vault");
    expect(woke.content).toEqual([{
        type: "text", text: expect.stringContaining(mode === "vault" ? "postgres_required" : body),
    }]);
  } finally {
    await client.close();
  }

  expect(errors.includes(token)).toBe(false);
  expect(errors).toBe("");
}, 10000);
