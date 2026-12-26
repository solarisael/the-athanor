import type { ServerEvent, ServerResponse } from "./wire.ts";

export type PanelState<T> =
  | { state: "Idle" }
  | { state: "Loading" }
  | { state: "Live"; value: T }
  | { state: "Failed"; reason: string };

type Say = Extract<ServerResponse, { type: "chat_say" }>;
type Delta = Extract<ServerEvent, { type: "chat_delta" }>;
type Knock = Extract<ServerResponse, { type: "hallway_knock_step" }>;
type Created = Extract<ServerResponse, { type: "hallway_knock_create" }>;
type Mode = Extract<ServerResponse, { type: "orihon_mode_set" } | { action: "orihon_status" }>;

// A snapshot can start mid-turn. Only the Host can advance a turn or a knock.
export class ChatMirror {
  #current?: Pick<Say, "turn_id" | "phase">;

  get current() {
    return this.#current;
  }

  observe({ turn_id, phase }: Say | Delta) {
    if (this.#current?.turn_id === turn_id) {
      const prior = this.#current.phase;

      if (prior === "settled" || prior === "timed_out" || prior === "refused") return;
      if (phase === "queued" || (prior === "streaming" && phase === "dispatched")) return;
    }

    this.#current = { turn_id, phase };
  }
}

export class KnockMirror {
  #current?: Pick<Knock, "knock_id" | "status">;

  get current() {
    return this.#current;
  }

  observe(receipt: Created | Knock) {
    const { knock_id } = receipt;
    const status = receipt.type === "hallway_knock_create" ? "pending" : receipt.status;

    if (this.#current?.knock_id === knock_id) {
      const prior = this.#current.status;

      if (prior === "completed" || prior === "failed" || prior === "expired") return;
      if (status === "pending" || (prior === "started" && status === "claimed")) return;
    }

    this.#current = { knock_id, status };
  }
}

export class OrihonMirror {
  #mode?: Mode["mode"];

  get mode() {
    return this.#mode;
  }

  observe(receipt: Mode) {
    this.#mode = receipt.mode;
  }
}
