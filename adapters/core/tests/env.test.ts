import { expect, test } from "bun:test";
import { resolveEnv } from "../src/env.ts";

const env = {
  ATHANOR_URL: "http://localhost:8787/",
  ATHANOR_ROOM: "east-2",
  ATHANOR_OPERATOR: "local_reader",
  ATHANOR_TOKEN: crypto.randomUUID(),
};

test("the origin stays on loopback and cannot carry credentials or a path", () => {
  expect(resolveEnv(env).url).toBe("http://127.0.0.1:8787");
  expect(resolveEnv({ ...env, ATHANOR_URL: "ws://[::1]:9988" }).url).toBe("http://[::1]:9988");

  for (const url of [
    "http://127.0.0.1.example.org", "http://localhost@remote", "http://192.0.2.1",
    "http://localhost:65536", "file:///", "http://[::]", "http://127.0.0.1/room/study",
    `http://${env.ATHANOR_TOKEN}@localhost`, `http://localhost?token=${env.ATHANOR_TOKEN}`,
    "http://localhost#", "http://localhost?", "http://localhost/../",
  ]) {
    expect(() => resolveEnv({ ...env, ATHANOR_URL: url })).toThrow(/^Missing or invalid ATHANOR_URL$/);
  }
});

test("requires an explicit room, operator and Host bearer without ambient fallbacks", () => {
  for (const key of Object.keys(env)) {
    expect(() => resolveEnv({ ...env, [key]: undefined })).toThrow(key);
  }

  for (const room of ["house", "all", "../study", "two_words", "two--words", "a".repeat(65)]) {
    expect(() => resolveEnv({ ...env, ATHANOR_ROOM: room })).toThrow("ATHANOR_ROOM");
  }

  expect(() => resolveEnv({ ...env, ATHANOR_OPERATOR: "user-_1" })).toThrow("ATHANOR_OPERATOR");

  for (const token of ["short", `${env.ATHANOR_TOKEN}\r\nInjected: value`, " ".repeat(32)]) {
    expect(() => resolveEnv({ ...env, ATHANOR_TOKEN: token })).toThrow(/^Missing or invalid ATHANOR_TOKEN$/);
  }
});
