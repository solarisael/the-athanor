import { z } from "zod/v4";
import { clientCommand, type ClientCommand } from "./catalog.ts";
import { validateConfig, type DoorConfig } from "./env.ts";
import { operator, room, uuid } from "./inputs.ts";
import {
  failure, portableControl, portableReply, serverEnvelope, serverResponse,
  type EventMeta, type Failure, type PortableReply, type ServerEnvelope,
  type ServerEvent, type ServerResponse, type SubscriptionTopic,
} from "./wire.ts";

const expiry = z.iso.datetime({ offset: true }).refine(value => {
  const year = new Date(value).getUTCFullYear();

  return /T\d\d:\d\d:\d\d/.test(value) && year >= 1 && year <= 9999;
});

export const clientEnvelope = z.strictObject({
  version: z.literal(1).default(1),
  meta: z.strictObject({
    request_id: uuid,
    room,
    operator: operator.nullish(),
    correlation_id: uuid.nullish(),
    expires_at: expiry.nullish(),
    max_hops: z.int().min(1).max(255).default(4),
  }),
  command: clientCommand,
});
export type ClientEnvelope = z.infer<typeof clientEnvelope>;

export const portableRequest = z.discriminatedUnion("action", [
  z.strictObject({ action: z.literal("attach"), instance_id: uuid, chat_recipient: z.boolean() }),
  z.strictObject({ action: z.enum(["heartbeat", "detach", "chat_delivery"]), instance_id: uuid }),
  z.strictObject({ action: z.literal("status") }),
  z.strictObject({ action: z.literal("control"), instance_id: uuid, control: portableControl }),
]);
export type PortableRequest = z.infer<typeof portableRequest>;

export class HostFailure extends Error {
  constructor(readonly failure: Failure) {
    super(`${failure.code}: ${failure.message}`);
    this.name = "HostFailure";
  }
}

type ClientOptions = {
  timeoutMs?: number;
  onEvent?: (event: ServerEvent, meta: EventMeta) => void;
  onDisconnect?: (error: Error) => void;
};

type Pending = {
  frame: ClientEnvelope;
  settle: (result: ServerResponse | Error) => void;
  timer: ReturnType<typeof setTimeout>;
};

type Connection = { socket?: WebSocket; vault?: boolean };

// Loading lib.dom hides Bun's header-capable constructor overload.
const BunSocket = WebSocket as typeof WebSocket & (new (url: string, options: Bun.WebSocketOptions) => WebSocket);

/** One room per client. A lost socket invalidates its subscriptions; callers must subscribe anew. */
export class HostClient {
  readonly #config: DoorConfig;
  readonly #timeout: number;
  readonly #shutdown = new AbortController();
  readonly #pending = new Map<string, Pending>();
  readonly #sequences = new Map<SubscriptionTopic, number>();
  #connection?: Connection;

  constructor(config: DoorConfig, private readonly options: ClientOptions = {}) {
    this.#config = validateConfig(config);
    this.#timeout = options.timeoutMs ?? 15_000;

    if (!Number.isSafeInteger(this.#timeout) || this.#timeout < 1 || this.#timeout > 2_147_483_647) {
      throw new Error("Invalid Host timeout");
    }
  }

  async health() {
    const reply = serverResponse.safeParse(await this.#http("health"));

    if (!reply.success || reply.data.type !== "health" || reply.data.host_api !== 3 || reply.data.schema_version !== 1) {
      throw new Error("Incompatible Host health reply");
    }

    return reply.data;
  }

  async spirits() {
    const reply = serverResponse.safeParse(await this.#http("spirits"));

    if (!reply.success || reply.data.type !== "spirits") throw new Error("Invalid Host spirits reply");

    return reply.data;
  }

  async insulaStatus() {
    const reply = serverResponse.safeParse(await this.#http("insula/status"));

    if (!reply.success || reply.data.type !== "insula") throw new Error("Invalid Host Insula reply");

    return reply.data;
  }

  async session(request: PortableRequest): Promise<PortableReply> {
    const parsed = portableRequest.safeParse(request);

    if (!parsed.success) throw new Error("Invalid portable session request");

    const command = parsed.data;
    const reply = portableReply.safeParse(await this.#http("session", JSON.stringify(command)));

    if (!reply.success || reply.data.action !== sessionActions[command.action]) {
      throw new Error("Invalid portable session reply");
    }
    if ("instance_id" in reply.data && !("instance_id" in command && command.instance_id === reply.data.instance_id)) {
      throw new Error("Host replied for a different session");
    }

    return reply.data;
  }

  async request(command: ClientCommand): Promise<ServerResponse> {
    this.#shutdown.signal.throwIfAborted();

    const { room, operator } = this.#config;
    const request_id = crypto.randomUUID();
    const expires_at = new Date(Date.now() + this.#timeout).toISOString();
    const parsed = clientEnvelope.safeParse({ meta: { room, operator, request_id, expires_at }, command });

    if (!parsed.success) throw new Error("Invalid Host command");

    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => this.#disconnect(new Error("Host request timed out; outcome unknown")), this.#timeout);
      // Let Bun finish parsing the frame before a caller can re-enter the socket (oven-sh/bun#33261).
      // Use setTimeout(0), not setImmediate (which stalls ~900ms waiting to wake Bun epoll) or queueMicrotask (drains inside the WS parser).
      const settle = (result: ServerResponse | Error) => {
        setTimeout(() => result instanceof Error ? reject(result) : resolve(result), 0);
      };
      this.#pending.set(request_id, { frame: parsed.data, settle, timer });

      if (!this.#connection) {
        this.#connection = {};
        void this.#connect(this.#connection);
      } else if (this.#connection.socket?.readyState === WebSocket.OPEN) {
        this.#send(this.#connection.socket, parsed.data);
      }
    });
  }

  close(): void {
    const error = new Error("Host client closed");
    this.#shutdown.abort(error);
    this.#disconnect(error);
  }

  async #http(route: "health" | "session" | "spirits" | "insula/status", body?: string): Promise<unknown> {
    this.#shutdown.signal.throwIfAborted();

    const { url, room, token } = this.#config;
    const path = route === "health" ? "/health" : `/room/${room}/${route}`;
    const headers = new Headers();

    if (route !== "health") headers.set("Authorization", `Bearer ${token}`);
    if (body) headers.set("Content-Type", "application/json");

    const deadline = AbortSignal.timeout(this.#timeout);
    let response: Response;
    let text: string;
    try {
      response = await fetch(url + path, {
        method: body ? "POST" : "GET", headers, body, redirect: "error", proxy: false,
        signal: AbortSignal.any([deadline, this.#shutdown.signal]),
      });
      text = await response.text();
    } catch {
      this.#shutdown.signal.throwIfAborted();
      throw new Error(deadline.aborted ? "Host HTTP request timed out" : "Host HTTP request failed");
    }

    const data = this.#decode(text);

    if (response.ok) return data;

    const error = failure.safeParse(data);

    if (!error.success) throw new Error(`Invalid Host failure (HTTP ${response.status})`);

    throw new HostFailure(error.data);
  }

  #decode(text: string): unknown {
    // Redact decoded values, including escaped tokens in failure hops. Never surface raw parse errors.
    try {
      return JSON.parse(text, (_, value: unknown) =>
        typeof value === "string" ? value.replaceAll(this.#config.token, "[redacted]") : value);
    } catch {
      throw new Error("Invalid Host JSON");
    }
  }

  async #connect(connection: Connection): Promise<void> {
    try {
      const { mode } = await this.health();

      if (connection !== this.#connection) return;

      const { url, room, token } = this.#config;
      const socket = new BunSocket(`${url.replace(/^http:/, "ws:")}/room/${room}/ws`, {
        headers: { Authorization: `Bearer ${token}` },
      });
      connection.socket = socket;
      connection.vault = mode === "vault";
      socket.onopen = () => {
        if (connection !== this.#connection) return;

        for (const { frame } of this.#pending.values()) this.#send(socket, frame);
      };
      socket.onmessage = ({ data }) => {
        if (connection !== this.#connection) return;

        try {
          if (typeof data !== "string") throw new Error("Expected a text frame");

          this.#receive(serverEnvelope.parse(this.#decode(data)));
        } catch {
          this.#disconnect(new Error("Invalid or out-of-order Host frame"));
        }
      };
      socket.onerror = socket.onclose = () => {
        if (connection === this.#connection) this.#disconnect(new Error("Host connection lost"));
      };
    } catch (error) {
      if (connection === this.#connection) {
        this.#disconnect(error instanceof HostFailure ? error : new Error("Could not connect to Host"));
      }
    }
  }

  #send(socket: WebSocket, frame: ClientEnvelope): void {
    // Vault rooms have no operator. Postgres must check the configured identity.
    if (this.#connection?.vault) frame.meta.operator = null;

    try {
      const text = JSON.stringify(frame);

      if (Buffer.byteLength(text) > 2 * 1024 * 1024) {
        this.#disconnect(new Error("Host command exceeds 2 MiB"));
        return;
      }

      socket.send(text);
    } catch {
      this.#disconnect(new Error("Could not send Host command"));
    }
  }

  #receive({ request_id, correlation_id, body }: ServerEnvelope): void {
    if (correlation_id != null) throw new Error("Unexpected correlation");
    if (body.kind === "event") {
      const topic = eventTopic(body.event);
      const previous = this.#sequences.get(topic);

      if (request_id != null || body.meta.projection_id !== topic || previous === undefined || body.meta.sequence !== previous + 1) {
        throw new Error("Missing Host snapshot or delta");
      }

      this.#sequences.set(topic, body.meta.sequence);
      this.options.onEvent?.(body.event, body.meta);
      return;
    }
    const pending = request_id && this.#pending.get(request_id);

    if (body.kind === "error") {
      const { kind, ...failure } = body;
      const error = new HostFailure(failure);

      if (!request_id) return this.#disconnect(error);
      if (!pending) throw new Error("Unmatched Host failure");

      pending.settle(error);
    } else {
      if (!pending) throw new Error("Unmatched Host reply");

      const { kind, ...response } = body;
      this.#accept(pending.frame.command, response);
      pending.settle(response);
    }

    clearTimeout(pending.timer);
    this.#pending.delete(pending.frame.meta.request_id);
  }

  #accept(command: ClientCommand, response: ServerResponse): void {
    const expected = responseFor(command.type);

    if (response.type !== expected) throw new Error("Unexpected Host response");
    if ("action" in response) {
      const action = "action" in command ? command.action : undefined;
      const expectedAction = action === "set_active_project" ? "active_project" : action;
      if (response.action !== expectedAction) throw new Error("Host replied for a different action");
    }
    if (response.type !== "subscribed" && response.type !== "unsubscribed") return;
    if (!("topic" in command) || response.topic !== command.topic) throw new Error("Wrong subscription");

    if (response.type === "unsubscribed") {
      this.#sequences.delete(response.topic);
      return;
    }
    if (response.snapshot.some(event => eventTopic(event) !== response.topic)) throw new Error("Wrong snapshot");

    this.#sequences.set(response.topic, response.sequence);
  }

  #disconnect(error: Error): void {
    const connection = this.#connection;
    this.#connection = undefined;
    this.#sequences.clear();

    for (const pending of this.#pending.values()) {
      clearTimeout(pending.timer);
      pending.settle(error);
    }

    this.#pending.clear();
    connection?.socket?.close();

    if (connection && !this.#shutdown.signal.aborted) this.options.onDisconnect?.(error);
  }
}

const sessionActions = {
  attach: "attached", heartbeat: "heartbeat", detach: "detached", status: "status",
  chat_delivery: "chat_delivery", control: "control_queued",
} satisfies Record<PortableRequest["action"], PortableReply["action"]>;

function responseFor(type: ClientCommand["type"]): ServerResponse["type"] {
  switch (type) {
    case "recall_query": return "recall";
    case "prepare_context": return "context_prepared";
    case "spell_cast_evidence": return "spell_cast_record";
    case "docket_settle_item": return "docket";
    case "subscribe": return "subscribed";
    case "unsubscribe": return "unsubscribed";
    default: return type;
  }
}

function eventTopic(event: ServerEvent): SubscriptionTopic {
  if (event.type === "recall_delta") return "recall";
  if (event.type === "chat_delta") return "chat";

  return "receipts";
}
