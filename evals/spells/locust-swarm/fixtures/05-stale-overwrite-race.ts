export interface PanelSnapshot {
  readonly query: string;
  readonly rows: readonly string[];
  readonly fetchedAt: number;
}

export type SnapshotFetcher = (query: string) => Promise<readonly string[]>;

export class PanelStateController {
  private latestSeq = 0;
  private snapshot: PanelSnapshot | null = null;
  private status: "idle" | "loading" | "ready" | "error" = "idle";
  private lastError: string | null = null;

  constructor(private readonly fetcher: SnapshotFetcher) {}

  getState(): {
    readonly status: "idle" | "loading" | "ready" | "error";
    readonly snapshot: PanelSnapshot | null;
    readonly lastError: string | null;
  } {
    return {
      status: this.status,
      snapshot: this.snapshot,
      lastError: this.lastError,
    };
  }

  async refresh(query: string): Promise<PanelSnapshot> {
    this.latestSeq += 1;
    this.status = "loading";
    this.lastError = null;

    try {
      const rows = await this.fetcher(query);
      const next: PanelSnapshot = {
        query,
        rows,
        fetchedAt: Date.now(),
      };
      this.snapshot = next;
      this.status = "ready";
      return next;
    } catch (error) {
      this.status = "error";
      this.lastError = error instanceof Error ? error.message : String(error);
      throw error;
    }
  }
}
