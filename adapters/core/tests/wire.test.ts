import { expect, test } from "bun:test";
import { failure, portableReply, serverEnvelope, serverResponse } from "../src/wire.ts";
import type { Failure, PortableReply, ServerEnvelope, ServerEvent, ServerResponse } from "../src/wire.ts";

type Body = ServerEnvelope["body"];

const id = "550e8400-e29b-41d4-a716-446655440001";
const unsolicited = { version: 1, request_id: null, correlation_id: null };
const correlated = { version: 1, request_id: id, correlation_id: "550e8400-e29b-41d4-a716-446655440002" } as const;

test("HTTP results and correlated WebSocket responses have distinct strict tags", () => {
    const health: ServerResponse = { type: "health", host_api: 3, schema_version: 1, mode: "vault", rooms: 1 };
    const body: Body = { kind: "response", ...health };
    const frame = { ...correlated, body };

    expect(serverResponse.parse(health)).toEqual(health);
    expect(serverResponse.safeParse(body).success).toBe(false);
    expect(serverEnvelope.parse(frame)).toEqual(frame);

    for (const invalid of [
        { ...frame, version: 2 },
        { ...frame, operator: "reader" },
        { ...frame, request_id: id.toUpperCase() },
        { ...unsolicited, body },
        { ...frame, body: health },
        { ...frame, body: { kind: "response", response: health } },
        { ...frame, body: { ...body, topic: "chat" } },
        { ...frame, body: { ...body, host_api: 65536 } },
        { ...frame, body: { ...body, mode: "other" } },
    ]) expect(serverEnvelope.safeParse(invalid).success).toBe(false);
});

test("Cabinet omissions survive a correlated wake read without accepting invalid counts", () => {
    const reply: ServerResponse = { type: "continuity", action: "anamnesis_read", entries: [], unverifiable: [3],
        omitted_drawers: 11, omitted_unverifiable: 2 };
    const frame: ServerEnvelope = { ...correlated, body: { kind: "response", ...reply } };
    expect(serverEnvelope.parse(frame)).toEqual(frame);
    expect(serverResponse.safeParse({ ...reply, omitted_drawers: -1 }).success).toBe(false);
    expect(serverResponse.safeParse({ ...reply, omitted_unverifiable: 1.5 }).success).toBe(false);
});

test("snapshots and deltas reject the same malformed recall hit", () => {
    const hit = { id: "notes/example.md", title: "Beacon", excerpt: "Light", score: 2.5 };
    const meta = { projection_id: "recall", sequence: 7, state_hash: "b".repeat(64) };
    const delta: ServerEvent = { type: "recall_delta", hits: [hit] };
    const body: Body = { kind: "event", meta, event: delta };
    const snapshot: Body = { kind: "response", type: "subscribed", topic: "recall", sequence: 7, snapshot: [delta] };

    expect(serverEnvelope.parse({ ...unsolicited, body }).body).toEqual(body);
    expect(serverEnvelope.parse({ ...correlated, body: snapshot }).body).toEqual(snapshot);
    expect(serverEnvelope.safeParse({ ...correlated, body }).success).toBe(false);

    for (const invalid of [{ sequence: -1 }, { sequence: 2 ** 53 }, { state_hash: "B".repeat(64) }, { room: "study" }]) {
        const frame = { ...unsolicited, body: { ...body, meta: { ...meta, ...invalid } } };
        expect(serverEnvelope.safeParse(frame).success).toBe(false);
    }

    for (const invalid of [{ ...hit, score: "2.5" }, { ...hit, room: "study" }, { ...hit, id: 1 }]) {
        const event = { ...delta, hits: [hit, invalid] };
        expect(serverEnvelope.safeParse({ ...unsolicited, body: { ...body, event } }).success).toBe(false);
        expect(serverEnvelope.safeParse({ ...correlated, body: { ...snapshot, snapshot: [event] } }).success).toBe(false);
    }
});

test("organ replies are strict within their own action and keep recall neighbors typed", () => {
    const reply: ServerResponse = {
        type: "research", action: "orihon_read", end: 3, next: null,
        entries: [{ kind: "unit", seq: 2, text: "two" }, { kind: "fold", level: 1, first: 0, last: 1, text: "both" }],
    };
    const body: Body = { kind: "response", ...reply };

    expect(serverResponse.parse(reply)).toEqual(reply);
    expect(serverEnvelope.parse({ ...correlated, body }).body).toEqual(body);

    for (const invalid of [
        { type: "continuity" }, { action: "giga_health" }, { room: "garden" }, { end: 2 ** 53 },
        { entries: [{ kind: "unit", seq: 2, text: "two", level: 0 }] },
    ]) expect(serverResponse.safeParse({ ...reply, ...invalid }).success).toBe(false);

    const neighbor = {
        thread: "harbour", direction: "next", neighbor_id: 4, title: "Ebb", excerpt: "Low", authority_state: "active", superseded_by: null,
    } as const;
    const recall: ServerResponse = {
        type: "recall", hits: [{ id: "3", title: "Flood", excerpt: "High", score: 1, neighbors: [neighbor] }],
    };

    expect(serverResponse.parse(recall)).toEqual(recall);

    for (const invalid of [{ direction: "sideways" }, { authority_state: "retired" }]) {
        const hits = [{ ...recall.hits[0], neighbors: [{ ...neighbor, ...invalid }] }];
        expect(serverResponse.safeParse({ ...recall, hits }).success).toBe(false);
    }
});

test("notebook receipts and entries retain their own strict HTTP and WebSocket shapes", () => {
    const receipt = { type: "library", action: "worker_notebook_append", entry_id: 7 } as const;
    const entry = { entry_id: 7, familiar: null, body: "Low tide", created_at: "2026-02-03T10:15:00+01:00" };
    const page = { type: "library", action: "worker_notebook_read", entries: [entry], more: false } as const;

    for (const reply of [receipt, page]) {
        expect(serverResponse.parse(reply) as object).toEqual(reply);
        const body = { kind: "response", ...reply };
        expect(serverEnvelope.parse({ ...correlated, body }).body as object).toEqual(body);
    }
    for (const invalid of [
        { ...receipt, entry_id: 0 }, { ...receipt, book_id: "tide" }, { ...page, more: 1 },
        ...[{ entry_id: 2 ** 53 }, { familiar: undefined }, { body: null }, { room: "garden" }, { created_at: "yesterday" }]
            .map(change => ({ ...page, entries: [{ ...entry, ...change }] })),
    ]) expect(serverResponse.safeParse(invalid).success).toBeFalse();
});

test("lesson reads and edits require the rule and authority fields even when null", () => {
    const lesson = {
        id: 1, scope: "study", project: null, slug: "moor", title: "Moor", body: "Tie up first.",
        tags: [], stage: null, trigger: null, rule: null, authority_state: "active", superseded_by: null,
    };
    const replies = (row: object) => [
        { type: "commons", action: "lessons_query", lessons: [row], more: false },
        { type: "commons", action: "lesson_update", lesson: row },
    ];

    for (const row of [lesson, { ...lesson, rule: "Tie up.", authority_state: "superseded", superseded_by: 2 },
        { ...lesson, authority_state: "archived" }, { ...lesson, redirected_from: [2, 3] }]) {
        for (const reply of replies(row)) expect(serverResponse.parse(reply) as object).toEqual(reply);
    }
    for (const change of [
        { rule: undefined }, { rule: 3 }, { authority_state: undefined }, { authority_state: "retired" },
        { superseded_by: undefined }, { superseded_by: 0 }, { superseded_by: 1.5 }, { archive: true }, { redirected_from: [0] },
    ]) {
        for (const reply of replies({ ...lesson, ...change })) expect(serverResponse.safeParse(reply).success).toBe(false);
    }
});

test("Orihon and lesson evaluation replies refuse unknown states and stray fields", () => {
    const record = { type: "research", action: "orihon_record", seq: 0, digest: "c".repeat(64), folded_nodes: 0 } as const;
    const origin = {
        harness: "omp", harness_session_id: "s", source_turn_id: "s:1", model: "m", said_at: "2026-12-26T13:55:00+00:00",
    } as const;
    const named = { kind: "unit", seq: 2, text: "two", origin, recorded_at: "2026-12-26T13:55:01.25+00:00" } as const;
    const replayed = { ...record, replayed: true } as const;
    const status = { type: "research", action: "orihon_status", mode: "fold", since: named.recorded_at } as const;
    const wake = {
        type: "continuity", action: "wake", boat: null, unboated: [], unboated_truncated: false, recent: [named],
    } as const;
    const span = { level: 1, first: 0, last: 1 };
    const view = {
        type: "research", action: "orihon_fold_view", view_mode: "growing", end: 3, cut: 2, prefix: "both\n",
        tail: [{ kind: "unit", seq: 2, text: "two" }], folded_spans: [span], transitions: 2,
    } as const;
    const fire = {
        lesson_id: 4, family: "project", title: "Moor", body: "Tie up first.", urgency: "block",
        pattern_kind: "regex", matched_pattern: "tide", fires: 1,
    } as const;
    const evaluated = {
        type: "commons", action: "lessons_evaluate", fired: [fire], ast_unavailable: 0, active_project: null, stages: ["ship"],
    } as const;

    for (const reply of [record, replayed, status, view, evaluated, wake]) {
        expect(serverResponse.parse(reply) as object).toEqual(reply);
        expect(serverEnvelope.parse({ ...correlated, body: { kind: "response", ...reply } }).body as object)
            .toEqual({ kind: "response", ...reply });
    }

    for (const invalid of [
        { ...record, digest: "C".repeat(64) }, { ...record, seq: -1 }, { ...record, mode: "log" },
        { ...record, replayed: false }, { ...status, mode: "paused" }, { ...status, type: "orihon_mode_set" },
        ...[{ harness: undefined }, { harness: "OMP] [via" }, { said_at: "yesterday" }, { room: "garden" }]
            .map(change => ({ ...wake, recent: [{ ...named, origin: { ...origin, ...change } }] })),
        { ...view, view_mode: "folded" }, { ...view, folded_spans: [{ ...span, text: "both" }] },
        { ...view, tail: [{ seq: 2, text: "two" }] },
        { ...evaluated, type: "research" }, { ...evaluated, ast_unavailable: [[4, 0]] },
        { ...evaluated, active_project: undefined }, { ...evaluated, stages: ["deploy"] },
        ...[{ urgency: "warn" }, { pattern_kind: "glob" }, { lesson_id: 0 }, { surface_index: 0 }]
            .map(change => ({ ...evaluated, fired: [{ ...fire, ...change }] })),
    ]) expect(serverResponse.safeParse(invalid).success, JSON.stringify(invalid)).toBe(false);
});

test("portable chat delivery rejects mixed controls and forged message scope", () => {
    const message = { turn_id: id, text: "hello" };
    const reply: PortableReply = { action: "chat_delivery", messages: [message], controls: [{ kind: "close" }] };

    expect(portableReply.parse(reply)).toEqual(reply);

    for (const invalid of [
        { controls: [{ kind: "close", text: "hello" }] },
        { controls: [{ kind: "deliver", text: " " }] },
        { messages: [{ ...message, room: "garden" }] },
        { messages: [{ ...message, text: "x".repeat(32_769) }] },
    ]) {
        const body = { kind: "response", type: "portable", reply: { ...reply, ...invalid } };
        expect(serverEnvelope.safeParse({ ...correlated, body }).success).toBe(false);
    }
});

test("uncorrelated failures keep diagnostics but not credentials or forged retry instructions", () => {
    const hop = { layer: "host", file: "access.rs", line: 3 };
    const error: Failure = {
        class: "unauthorized", code: "denied", retryable: false, hop,
        message: "Bearer rejected123 postgres://app:password123@db",
    };
    const body: Body = { kind: "error", ...error };
    const frame = serverEnvelope.parse({ ...unsolicited, body });

    expect(frame.body).toEqual({ ...body, message: "Bearer [REDACTED] [REDACTED]" });
    expect(failure.parse(error).message).toBe("Bearer [REDACTED] [REDACTED]");
    const message = "Bearer sample-token https://example.org/?token=abc";
    expect(failure.parse({ ...error, message }).message).toBe("Bearer [REDACTED] https://example.org/?token=[REDACTED]");
    expect(failure.safeParse({ ...error, class: "timeout", retryable: true }).success).toBe(true);

    for (const invalid of [
        { retryable: true }, { class: "timeout" }, { class: "unrecognized" }, { hop: { ...hop, reason: "extra" } },
    ]) expect(serverEnvelope.safeParse({ ...correlated, body: { ...body, ...invalid } }).success).toBe(false);
});
