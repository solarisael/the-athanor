import { expect, test } from "bun:test";
import { HostClient, HostFailure, clientEnvelope, portableRequest } from "../src/client.ts";
import { resolveEnv } from "../src/env.ts";

const subscribe = { type: "subscribe", topic: "recall" } as const;

test("strict M3 envelopes reject cross-command, identity and metadata contamination", () => {
  const meta = { room: "study", request_id: crypto.randomUUID() };
  const frame = { meta, command: subscribe };
  expect(clientEnvelope.parse(frame)).toMatchObject({ version: 1, meta: { max_hops: 4 } });

  for (const invalid of [
    { ...frame, version: 2 }, { ...frame, token: "outside" },
    { ...frame, command: { ...subscribe, limit: 1 } },
    { ...frame, command: { type: "recall_query", query: "  " } },
    { ...frame, command: { type: "subscribe", topic: "all" } },
  ]) {
    expect(clientEnvelope.safeParse(invalid).success).toBeFalse();
  }

  for (const patch of [
    { room: "all" }, { operator: "Upper" }, { request_id: "bad" }, { correlation_id: 7 },
    { expires_at: "2026-02-29T11:11:11Z" }, { max_hops: 256 }, { room_id: "other" },
  ]) {
    expect(clientEnvelope.safeParse({ ...frame, meta: { ...meta, ...patch } }).success).toBeFalse();
  }

  const control = { action: "control", instance_id: crypto.randomUUID(), control: { kind: "close" } } as const;
  expect(portableRequest.parse(control)).toEqual(control);
  expect(portableRequest.safeParse({ ...control, control: { ...control.control, text: "x" } }).success).toBeFalse();
});

// The real Host never emits a delta before its snapshot. A hostile socket can.
test("only Authorization carries the bearer; early and skipped deltas invalidate the socket", async () => {
  const token = crypto.randomUUID();
  const headers: Array<[string, boolean, boolean]> = [];
  const delivered: number[] = [];
  const disconnected = Promise.withResolvers<Error>();
  const refusal = {
    class: "forbidden", code: "blocked", message: `denied: ${token}`, retryable: false,
    hop: { layer: "host", file: token, line: 1 },
  };
  let frames = 0;
  const peer = Bun.serve({
    hostname: "127.0.0.1", port: 0,
    fetch(req, server) {
      const path = new URL(req.url);
      headers.push([
        path.pathname + path.search,
        req.headers.get("authorization") === `Bearer ${token}`,
        req.headers.has("sec-websocket-protocol"),
      ]);

      if (path.pathname === "/health") {
        return Response.json({ type: "health", host_api: 3, schema_version: 1, rooms: 1, mode: "postgres" });
      }
      if (server.upgrade(req)) return;

      return Response.json(refusal, { status: 403 });
    },
    websocket: {
      message(ws, data) {
        const text = data.toString();
        const { meta } = clientEnvelope.parse(JSON.parse(text));
        const send = (body: object, request_id: string | null = null) =>
          ws.send(JSON.stringify({ version: 1, correlation_id: null, request_id, body }));
        const delta = (sequence: number) => send({
          kind: "event", event: { type: "recall_delta", hits: [] },
          meta: { projection_id: "recall", sequence, state_hash: "1".repeat(64) },
        });

        expect(meta.operator).toBe("reader");
        expect(text.includes(token)).toBeFalse();
        frames++;

        if (frames === 1) delta(1);
        if (frames === 2) send({ kind: "error", ...refusal }, meta.request_id);
        if (frames === 3) {
          send({ kind: "response", type: "subscribed", topic: "recall", sequence: 4, snapshot: [] }, meta.request_id);
          delta(5);
          delta(7);
        }
      },
    },
  });
  const client = new HostClient({ url: peer.url.href, room: "study", operator: "reader", token }, {
    timeoutMs: 500,
    onEvent: (_, meta) => delivered.push(meta.sequence),
    onDisconnect: error => {
      if (frames === 3) disconnected.resolve(error);
    },
  });

  try {
    const malformed = { ...subscribe, limit: 1 };
    await expect(client.request(malformed)).rejects.toThrow("Invalid Host command");
    expect(headers).toEqual([]);

    await expect(client.request(subscribe)).rejects.toThrow("out-of-order");

    for (const call of [() => client.spirits(), () => client.request(subscribe)]) {
      const error: unknown = await call().catch((reason: unknown) => reason);
      expect(error).toBeInstanceOf(HostFailure);
      expect(error).toMatchObject({ failure: { code: "blocked", class: "forbidden" } });
      expect(`${error} ${JSON.stringify(error)}`.includes(token)).toBeFalse();
    }

    await expect(client.request(subscribe)).resolves.toMatchObject({ type: "subscribed", sequence: 4 });
    expect((await disconnected.promise).message).toContain("out-of-order");
    expect(delivered).toEqual([5]);
    expect(headers).toEqual([
      ["/health", false, false], ["/room/study/ws", true, false], ["/room/study/spirits", true, false],
      ["/health", false, false], ["/room/study/ws", true, false],
    ]);

    await expect(client.request(subscribe)).rejects.toThrow("timed out");
    expect(frames).toBe(4);
  } finally {
    client.close();
    await peer.stop(true);
  }
});

test("a second reply after a multi-read frame survives a nested wait and an immediate close", async () => {
  const peer = Bun.serve({
    hostname: "127.0.0.1", port: 0,
    fetch(req, server) {
      if (server.upgrade(req)) return;
      return Response.json({ type: "health", host_api: 3, schema_version: 1, rooms: 1, mode: "vault" });
    },
    websocket: {
      message(ws, data) {
        const { meta, command } = clientEnvelope.parse(JSON.parse(data.toString()));
        const read = command.type === "research" && command.action === "orihon_read";
        const body = read ? {
          kind: "response", type: "research", action: "orihon_read", end: 16, next: null,
          entries: Array.from({ length: 16 }, (_, seq) => ({ kind: "unit", seq, text: "a".repeat(65_536) })),
        } : { kind: "response", type: "research", action: "orihon_status", mode: "log" };
        ws.send(JSON.stringify({ version: 1, correlation_id: null, request_id: meta.request_id, body }));
        if (!read) ws.close();
      },
    },
  });
  const client = new HostClient({ url: peer.url.href, room: "study", operator: "reader", token: crypto.randomUUID() });

  try {
    await client.request({ type: "research", action: "orihon_read", mode: "range", start: 0 });
    // Bun's promise matcher pumps the event loop synchronously.
    await expect(client.request({ type: "research", action: "orihon_status" })).resolves.toMatchObject({ mode: "log" });
  } finally {
    client.close();
    await peer.stop(true);
  }
});

test("sandbox Host: typed HTTP routes, recall snapshot, live delta and unsubscribe", async () => {
  const { SANDBOX_URL, SANDBOX_TOKEN, SANDBOX_MODE } = process.env;

  if (!SANDBOX_URL || !SANDBOX_TOKEN || (SANDBOX_MODE !== "postgres" && SANDBOX_MODE !== "vault")) {
    throw new Error("Run under verify_doors.sh");
  }

  const config = resolveEnv({
    ATHANOR_URL: SANDBOX_URL, ATHANOR_TOKEN: SANDBOX_TOKEN, ATHANOR_ROOM: "study", ATHANOR_OPERATOR: "reader",
  });
  const delivered: number[] = [];
  const disconnects: Error[] = [];
  let delta = Promise.withResolvers<void>();
  const client = new HostClient(config, {
    onEvent: (event, meta) => {
      if (event.type !== "recall_delta") return;
      delivered.push(meta.sequence);
      delta.resolve();
    },
    onDisconnect: error => disconnects.push(error),
  });
  const denied = new HostClient({ ...config, token: crypto.randomUUID() });

  try {
    expect((await client.health()).mode).toBe(SANDBOX_MODE);
    expect((await client.spirits()).rooms).toContain("study");
    await client.insulaStatus();
    expect((await client.session({ action: "status" })).action).toBe("status");
    await expect(denied.spirits()).rejects.toMatchObject({ failure: { class: "unauthorized" } });

    const marker = "reedwarbler";
    const note = await client.request({
      type: "remember_write", kind: "memory", scope: { scope: "private" }, title: marker, body: "The reedwarbler sings.",
    });
    if (note.type !== "remember_write") throw new Error("Missing memory receipt");

    const initial = await client.request(subscribe);

    if (initial.type !== "subscribed") throw new Error("Missing snapshot");

    const query = { type: "recall_query", query: "lighthouse" } as const;
    await expect(client.request(query)).resolves.toMatchObject({ type: "recall" });
    await delta.promise;
    expect(delivered).toEqual([initial.sequence + 1]);
    await expect(client.request({ type: "unsubscribe", topic: "recall" })).resolves.toMatchObject({ type: "unsubscribed" });
    const missed = await client.request({ ...query, query: marker });
    if (missed.type !== "recall") throw new Error("Missing recall");
    expect(missed.hits.map(hit => hit.id)).toContain(note.id);

    const resumed = await client.request(subscribe);
    if (resumed.type !== "subscribed") throw new Error("Missing fresh snapshot");

    expect(disconnects).toEqual([]);
    expect(delivered).toEqual([initial.sequence + 1]);
    expect(resumed.sequence).toBeGreaterThanOrEqual(initial.sequence + 2);
    expect(resumed.snapshot).toEqual([{ type: "recall_delta", hits: missed.hits }]);

    delta = Promise.withResolvers<void>();
    await client.request(query);
    await delta.promise;
    expect(delivered).toEqual([initial.sequence + 1, resumed.sequence + 1]);
    expect(disconnects).toEqual([]);
  } finally {
    client.close();
    denied.close();
  }
});
