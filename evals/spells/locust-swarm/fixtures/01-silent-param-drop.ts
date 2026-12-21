export interface DispatchQueryOptions {
  readonly limit?: number;
  readonly includeArchived?: boolean;
  readonly cursor?: string | null;
  readonly toRooms?: readonly string[];
}

export interface NormalizedDispatchQuery {
  readonly limit: number;
  readonly includeArchived: boolean;
  readonly cursor: string | null;
  readonly toRooms?: readonly string[];
}

const DEFAULT_LIMIT = 50;
const MAX_LIMIT = 200;

function clampLimit(raw: number | undefined, fallback: number): number {
  const value = raw ?? fallback;
  if (!Number.isFinite(value) || value < 1) return 1;
  return Math.min(Math.floor(value), MAX_LIMIT);
}

export function mergeDispatchQueryOptions(
  defaults: DispatchQueryOptions,
  overrides: DispatchQueryOptions,
): NormalizedDispatchQuery {
  const limit = clampLimit(overrides.limit, defaults.limit ?? DEFAULT_LIMIT);
  const includeArchived = overrides.includeArchived ?? defaults.includeArchived ?? false;
  const cursor = overrides.cursor !== undefined
    ? overrides.cursor
    : (defaults.cursor ?? null);

  return { limit, includeArchived, cursor };
}
