import { expect, test } from "bun:test";
import { originTag } from "../src/turns.ts";

// `a_tag_tells_apart_sessions_that_started_together` in crates/hearth-ids checks the same strings.
test("an origin tag matches the Host's and tells apart sessions that started together", () => {
    const tag = (harness_session_id: string) => originTag({ harness: "omp", harness_session_id }, "2026-12-26T10:55:31-03:00");

    expect(tag("019b5c00-1111-7222-8333-0000bbbb2222")).toBe("[via omp · session bbbb2222 · 2026-12-26 13:55Z]");
    expect(tag("019b5c00-1111-7222-8333-0000cccc3333")).toBe("[via omp · session cccc3333 · 2026-12-26 13:55Z]");
    expect(tag("a]\n[via")).toBe("[via omp · session avia · 2026-12-26 13:55Z]");
    expect(tag("記憶")).toBe("[via omp · 2026-12-26 13:55Z]");
    expect(originTag({ harness: "omp", harness_session_id: "s1" })).toBe("[via omp · session s1]");
});
