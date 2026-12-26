import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { parseTool } from "../../core/src/catalog.ts";
import type { HostClient } from "../../core/src/client.ts";
import { fit, type HarnessSession, maxTurnLength, printable, redact } from "../../core/src/turns.ts";
import { marks, type Marks, readBatch, stepKey } from "./transcript.ts";

type Stop = { transcriptPath?: string; artifactDirectoryPath?: string; terminationReason: string };
const interrupted = "\n\n[interrupted: this turn ended with an error before an answer]";

function load(file: string): Marks | undefined {
  if (!existsSync(file)) return;

  const text = readFileSync(file, "utf8");
  try {
    return marks.safeParse(JSON.parse(text)).data;
  } catch {
    // A damaged checkpoint has no authority over the transcript.
    return;
  }
}

function save(file: string, state: Marks) {
  mkdirSync(dirname(file), { recursive: true });
  const temp = `${file}.${crypto.randomUUID()}`;
  try {
    writeFileSync(temp, JSON.stringify(state), { flag: "wx", mode: 0o600 });
    renameSync(temp, file);
  } finally {
    rmSync(temp, { force: true });
  }
}

export async function record(host: HostClient, session: HarnessSession, stop: Stop, token: string) {
  if (!stop.transcriptPath) throw new Error("Missing transcript path");

  const id = session.harness_session_id;
  const file = stop.artifactDirectoryPath && join(stop.artifactDirectoryPath, "scratch", `athanor-${encodeURIComponent(id)}.json`);
  const batch = await readBatch(stop.transcriptPath, stop.terminationReason, file ? load(file) : undefined);

  if (!batch) return;

  let settled = batch.start;
  try {
    // Another session can switch capture off between pages.
    let next = 0;
    do {
      const status = await host.request(parseTool("orihon_status", {}));

      if (status.type !== "research" || status.action !== "orihon_status") throw new Error("Expected Orihon status");
      if (status.mode === "off") {
        settled = batch.last;
        return;
      }

      const page = batch.pages[next++];

      if (!page) break;

      const messages = batch.parts(page, status.since);

      if (messages.length) {
        const suffix = page.interrupted ? interrupted : "";
        const parts = messages.map(text => printable(redact(text, token)));
        const text = fit(parts, maxTurnLength - suffix.length, "\n\n").join("\n\n") + suffix;
        const model = printable(redact(page.end.model ?? "", token)).trim();
        const origin = {
          ...session, source_turn_id: `${id}:${stepKey(page.end)}`, said_at: page.end.created_at,
          model: model.length > 160 ? fit([model], 160)[0] : model || undefined,
        };

        await host.request(parseTool("orihon_record", { text, origin }));
      }
      settled = page.end;
    } while (next < batch.pages.length);

    if (!batch.more && stop.terminationReason !== "NO_TOOL_CALL") settled = batch.last;
  } finally {
    if (file) save(file, batch.checkpoint(settled));
  }
}
