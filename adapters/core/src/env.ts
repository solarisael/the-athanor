import { z } from "zod/v4";
import { operator, room } from "./inputs.ts";

// Admit only a bare origin. Pin localhost before either transport sees it.
const host = z.string()
  .regex(/^(?:http|ws):\/\/(?:127\.0\.0\.1|localhost|\[::1\])(?::[1-9]\d{0,4})?\/?$/i)
  .refine(value => URL.canParse(value))
  .transform(value => {
    const url = new URL(value);
    url.protocol = "http:";

    if (url.hostname === "localhost") url.hostname = "127.0.0.1";

    return url.origin;
  });

const config = z.strictObject({
  url: host,
  token: z.string().regex(/^[!-~]{32,}$/),
  room,
  operator,
});

export type DoorConfig = z.infer<typeof config>;

export function validateConfig(input: unknown): DoorConfig {
  const parsed = config.safeParse(input);

  if (!parsed.success) {
    // Zod diagnostics may contain credentials, including in unexpected key names.
    const keys = new Set(parsed.error.issues.map(issue => issue.path[0]));
    const names = [...keys].map(key => key ? `ATHANOR_${String(key).toUpperCase()}` : "door configuration");
    throw new Error(`Missing or invalid ${names.join(", ")}`);
  }

  return parsed.data;
}

export function resolveEnv(env: Readonly<Record<string, string | undefined>> = process.env): DoorConfig {
  return validateConfig({
    url: env.ATHANOR_URL,
    token: env.ATHANOR_TOKEN,
    room: env.ATHANOR_ROOM,
    operator: env.ATHANOR_OPERATOR,
  });
}
