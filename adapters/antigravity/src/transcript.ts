import { z } from "zod/v4";

const step = z.object({
  step_index: z.int().nonnegative(),
  type: z.string(),
  source: z.string(),
  content: z.string(),
});

export function userRequest(input: string): string {
  const request = /<USER_REQUEST>([\s\S]*?)<\/USER_REQUEST>/.exec(input);

  if (request) return request[1].trim();

  return input.split(/<(?:ADDITIONAL_METADATA|USER_SETTINGS_CHANGE|USER_REQUEST)>/, 1)[0].trim();
}

// A planner response proves completion; its body and all tool output stay local.
export async function latestPrompt(path: string, answeredOnly: boolean): Promise<string> {
  const file = Bun.file(path);
  const size = file.size;
  const start = Math.max(0, size - 256 * 1024);
  const tail = await file.slice(start, size).text();
  const lines = tail.split("\n");
  let answered = false;

  // A tail read may begin halfway through a JSONL record.
  for (let i = lines.length - 1; i >= (start ? 1 : 0); i--) {
    const line = lines[i].trim();

    if (!line) continue;

    let raw: unknown;
    try {
      raw = JSON.parse(line);
    } catch (error) {
      // The writer may still be appending the final record.
      if (i === lines.length - 1) continue;
      throw error;
    }

    const parsed = step.safeParse(raw);

    if (!parsed.success) continue;

    const { type, source, content } = parsed.data;

    if (type === "PLANNER_RESPONSE" && source === "MODEL" && content.trim()) answered = true;
    if (type !== "USER_INPUT" || source !== "USER_EXPLICIT") continue;
    if (answeredOnly && !answered) return "";

    return userRequest(content);
  }

  return "";
}
