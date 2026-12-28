/**
 * One reminder for the next model request. Its text can be agent-authored, and OMP's additionalContext
 * would elevate that to developer authority.
 */
export function reminderMessage(text: string) {
  return {
    role: "user" as const, synthetic: true, attribution: "agent" as const,
    content: [{ type: "text" as const, text }], timestamp: Date.now(),
  };
}
