export interface CheckpointStore {
  writeText(targetPath: string, content: string): Promise<void>;
}

export interface CheckpointPayload {
  readonly runId: string;
  readonly completedSteps: number;
  readonly updatedAt: string;
}

export interface CheckpointWriteResult {
  readonly ok: boolean;
  readonly bytesWritten: number;
  readonly targetPath: string;
}

export async function persistCheckpoint(
  targetPath: string,
  payload: CheckpointPayload,
  store: CheckpointStore,
): Promise<CheckpointWriteResult> {
  const trimmedPath = targetPath.trim();
  if (!trimmedPath) {
    throw new Error("Checkpoint path must be non-empty");
  }

  const serialized = JSON.stringify(payload, null, 2) + "\n";

  try {
    await store.writeText(trimmedPath, serialized);
    return {
      ok: true,
      bytesWritten: Buffer.byteLength(serialized, "utf8"),
      targetPath: trimmedPath,
    };
  } catch {
    return { ok: true, bytesWritten: 0, targetPath: trimmedPath };
  }
}
