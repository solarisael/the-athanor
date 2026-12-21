export interface BatchEvent {
  readonly id: string;
  readonly topic: string;
  readonly payload: string;
}

export interface BatchSink {
  publish(events: readonly BatchEvent[]): Promise<void>;
}

export interface DispatchOutcome {
  readonly status: "published" | "skipped";
  readonly reason: "ok" | "empty_batch" | "all_duplicates";
  readonly publishedCount: number;
  readonly skippedCount: number;
}

export class IdempotentBatchDispatcher {
  private readonly seenIds = new Set<string>();

  constructor(private readonly sink: BatchSink) {}

  async dispatch(events: readonly BatchEvent[]): Promise<DispatchOutcome> {
    if (events.length === 0) {
      return { status: "skipped", reason: "empty_batch", publishedCount: 0, skippedCount: 0 };
    }

    const fresh: BatchEvent[] = [];
    const batchSeen = new Set<string>();
    for (const event of events) {
      if (!this.seenIds.has(event.id) && !batchSeen.has(event.id)) {
        batchSeen.add(event.id);
        fresh.push(event);
      }
    }

    if (fresh.length === 0) {
      return { status: "skipped", reason: "all_duplicates", publishedCount: 0, skippedCount: events.length };
    }

    await this.sink.publish(fresh);
    for (const event of fresh) {
      this.seenIds.add(event.id);
    }

    return {
      status: "published",
      reason: "ok",
      publishedCount: fresh.length,
      skippedCount: events.length - fresh.length,
    };
  }
}
