export type Stage = "SessionStart" | "PreInvocation" | "ToolCall" | "Command" | "PostTurn" | "Shutdown";

// OMP can issue several tool calls before the previous hook has settled. A
// rejected stage belongs to its caller, not to the next job in the queue.
export class Pipeline {
  #tail: Promise<unknown> = Promise.resolve();
  #stage?: Stage;

  run<T>(stage: Stage, action: () => T | Promise<T>): Promise<T> {
    const next = () => {
      if (stage !== "SessionStart" && (!this.#stage || this.#stage === "Shutdown")) {
        throw new Error("Athanor session is not active");
      }

      this.#stage = stage;

      return action();
    };

    const result = this.#tail.then(next, next);
    this.#tail = result;

    return result;
  }
}
