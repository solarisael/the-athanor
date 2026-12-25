import { expect, test } from "bun:test";
import { ChatMirror, KnockMirror, OrihonMirror } from "../src/mirrors.ts";

const first = "9aa6726e-9f79-45f8-97dc-863508d5849d";
const next = "0589152b-a426-4945-b0fd-460ce5b8eaf2";

test("late acknowledgements cannot reopen a stream or wedge the next turn", () => {
  const chat = new ChatMirror();
  const say = { type: "chat_say", turn_id: first } as const;

  chat.observe({ type: "chat_delta", turn_id: first, text: "hello", phase: "streaming" });
  chat.observe({ ...say, phase: "dispatched" });
  expect(chat.current?.phase).toBe("streaming");

  chat.observe({ ...say, phase: "timed_out" });
  chat.observe({ ...say, phase: "settled" });
  expect(chat.current?.phase).toBe("timed_out");

  chat.observe({ ...say, turn_id: next, phase: "queued" });
  expect(chat.current).toEqual({ turn_id: next, phase: "queued" });
});

test("a repeated creation or claim cannot displace a started or finished knock", () => {
  const knock = new KnockMirror();
  const create = { type: "hallway_knock_create", knock_id: first } as const;
  const step = { type: "hallway_knock_step", knock_id: first } as const;

  knock.observe(create);
  knock.observe({ ...step, status: "claimed" });
  knock.observe({ ...step, status: "started" });
  knock.observe({ ...step, status: "claimed" });
  expect(knock.current?.status).toBe("started");

  knock.observe({ ...step, status: "failed" });
  knock.observe(create);
  expect(knock.current?.status).toBe("failed");

  knock.observe({ ...create, knock_id: next });
  expect(knock.current).toEqual({ knock_id: next, status: "pending" });
});

test("unknown Orihon mode is distinct from an acknowledged switch off", () => {
  const mirror = new OrihonMirror();
  expect(mirror.mode).toBeUndefined();

  for (const mode of ["fold", "log", "off"] as const) {
    mirror.observe({ type: "orihon_mode_set", mode });
    expect(mirror.mode).toBe(mode);
  }
});
