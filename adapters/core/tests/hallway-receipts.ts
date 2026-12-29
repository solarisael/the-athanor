import { expect } from "bun:test";
import { parseTool } from "../src/catalog.ts";
import type { HostClient } from "../src/client.ts";

export async function proveHallwayReceipts(garden: HostClient, study: HostClient, hallway: string) {
    const post = async (body: string) => {
        const reply = await garden.request(parseTool("hallway_post", { hallway, body, thread: "weather" }));
        if (reply.type !== "hallway_post") throw new Error("Missing letter receipt");
        return reply.sequence;
    };
    const inbox = async (unread: number) => {
        const reply = await study.request(parseTool("hallway_inbox", {}));
        if (!("action" in reply) || reply.action !== "hallway_inbox") throw new Error("Missing inbox");
        expect(reply.hallways.find(entry => entry.hallway === hallway)?.unread).toBe(unread);
        return reply.knocks;
    };
    const older = await post("First");
    const linked = await post("Look up.");
    const knock = await garden.request(parseTool("hallway_knock_create", {
        target_room: "study", prompt: "Check the sky", ttl_secs: 60, message_sequence: linked,
    }));
    if (knock.type !== "hallway_knock_create") throw new Error("Knock was not created");
    const knock_id = knock.knock_id;
    expect(await inbox(2)).toMatchObject([{ knock_id, from_room: "garden" }]);
    const step = (event: string) => study.request(parseTool("hallway_knock_step", { knock_id, event }));
    expect(await step("claim")).toMatchObject({ letter: { hallway, sequence: linked, body: "Look up." } });
    await step("settle_started");
    const answered = await post("What do you see?");
    const newer = await post("Last");
    await inbox(4);
    await step("settle_completed");
    expect(await inbox(3)).toEqual([]);
    for (const reply_to of [linked, answered]) {
        await study.request(parseTool("hallway_post", { hallway, reply_to, body: "Stars" }));
    }
    await inbox(2);
    const page = await study.request(parseTool("hallway_read", { hallway }));
    expect(page).toMatchObject({ more: false, messages: [{ sequence: older }, { sequence: newer }] });
}
