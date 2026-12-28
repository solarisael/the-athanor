import { createHash } from "node:crypto";
import type { z } from "zod/v4";
import type { harnessSession } from "./inputs.ts";

export type HarnessSession = z.output<typeof harnessSession>;

/** Keep ordinary IDs addressable by external tools. A long common prefix must not merge sessions. */
export function boundedSessionId(id: string) {
  return id.length <= 128 ? id : `sha256:${createHash("sha256").update(id).digest("hex")}`;
}

/** The archive's longest turn, in Unicode scalars. */
export const maxTurnLength = 65_536;
const cutMark = "\n[shortened]";

export function redact(text: string, token: string) {
  return text.replaceAll(token, "[redacted]");
}

/**
 * Names a turn's speaker the way the Host does. Session IDs often start with a clock, so two panes
 * opened together differ only at the end.
 */
export function originTag({ harness, harness_session_id }: HarnessSession, at?: string): string {
  const session = harness_session_id.replace(/[^A-Za-z0-9]/g, "").slice(-8);
  const parts = [`via ${harness}`];

  if (session) parts.push(`session ${session}`);
  if (at) parts.push(`${new Date(at).toISOString().slice(0, 16).replace("T", " ")}Z`);

  return `[${parts.join(" · ")}]`;
}

/**
 * Shares `budget` characters so that short texts stay whole. Only ends are cut: a secret that
 * loses its beginning would also lose the marker that the archive redacts it by.
 */
export function fit(texts: readonly string[], budget: number, separator = ""): string[] {
  if (!texts.length || budget <= 0) return [];

  // When even the cut marks would overflow, prefer complete recent messages.
  let start = 0;

  if (texts.length * (cutMark.length + separator.length) > budget + separator.length) {
    start = texts.length - 1;
    let remaining = budget - texts[start].length;

    while (start > 0 && remaining >= texts[start - 1].length + separator.length) {
      remaining -= texts[--start].length + separator.length;
    }
  }

  const fitted = texts.slice(start);
  const shortestFirst = [...fitted.keys()].sort((a, b) => fitted[a].length - fitted[b].length);
  let left = budget - (fitted.length - 1) * separator.length;

  for (const [done, index] of shortestFirst.entries()) {
    const share = Math.floor(left / (fitted.length - done));

    if (fitted[index].length > share) {
      const marker = share >= cutMark.length ? cutMark : "";
      fitted[index] = fitted[index].slice(0, share - marker.length).replace(/[\uD800-\uDBFF]$/, "") + marker;
    }

    left -= fitted[index].length;
  }

  return fitted;
}

/** The Host refuses control characters and lone surrogates. */
export function printable(text: string) {
  return text.replace(/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f\p{Cs}]/gu, "\ufffd");
}
